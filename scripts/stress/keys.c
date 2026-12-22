// Posts real keyboard events through Quartz at a steady rate, the way a held or tapped key
// arrives. A compiled helper, because a JavaScript-for-Automation loop could not keep the rate:
// its bridge calls bunched the presses 0.3 ms to 120 ms apart.
//
//   keys <keycode> <hz> <count> [modifiers|-] [repeat|tap] [send log]
//   keycodes: 124 right arrow, 123 left arrow, 12 Q, 3 F, 23 5, 36 Return
//   modifiers: a comma list of cmd, ctrl, opt, shift (e.g. ctrl,cmd)
//
// `repeat` (the default) is what a held key sends: one key-down, then key-downs flagged as
// auto-repeat, then the key-up. `tap` is a key-down and key-up per press. The send log is one
// epoch-millisecond time per key, for the key-to-screen latency in analyze.py.
//
// KEYS_PID=<pid> sends the events to that process only. run.sh always sets it: without it the keys
// go to whatever app has the focus, and Cmd+Q would close that one.
//
// Build: clang -O2 -framework ApplicationServices -o keys keys.c
#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>

static double now_ms(void) {
    struct timeval tv;
    gettimeofday(&tv, NULL);
    return tv.tv_sec * 1000.0 + tv.tv_usec / 1000.0;
}

static pid_t target = 0;

static void post(CGEventRef event) {
    if (target > 0) {
        CGEventPostToPid(target, event);
    } else {
        CGEventPost(kCGHIDEventTap, event);
    }
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: keys <keycode> <hz> <count> [cmd|-] [repeat|tap] [send log]\n");
        return 2;
    }
    const char *pid = getenv("KEYS_PID");
    if (pid) target = (pid_t)atoi(pid);
    CGKeyCode code = (CGKeyCode)atoi(argv[1]);
    double hz = atof(argv[2]);
    int count = atoi(argv[3]);
    const char *mods = argc > 4 ? argv[4] : "-";
    int tap = argc > 5 && strcmp(argv[5], "tap") == 0;
    FILE *log = argc > 6 ? fopen(argv[6], "w") : NULL;
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
    CGEventRef down = CGEventCreateKeyboardEvent(source, code, true);
    CGEventRef repeat = CGEventCreateKeyboardEvent(source, code, true);
    CGEventRef up = CGEventCreateKeyboardEvent(source, code, false);
    if (!down || !repeat || !up) return 1;
    CGEventSetIntegerValueField(repeat, kCGKeyboardEventAutorepeat, 1);
    // A modifier is a key of its own. Setting only the flag on the events latched it in the
    // system's keyboard state, and every later arrow arrived as Cmd+arrow (a batch jump). So each
    // modifier is pressed before and released after, like a person does it.
    struct { const char *name; CGKeyCode code; CGEventFlags flag; } table[] = {
        { "cmd", 55, kCGEventFlagMaskCommand }, { "shift", 56, kCGEventFlagMaskShift },
        { "opt", 58, kCGEventFlagMaskAlternate }, { "ctrl", 59, kCGEventFlagMaskControl },
    };
    CGEventFlags flags = 0;
    int held[4], n_held = 0;
    for (int m = 0; m < 4; m++) {
        if (strstr(mods, table[m].name)) {
            flags |= table[m].flag;
            CGEventRef press = CGEventCreateKeyboardEvent(source, table[m].code, true);
            CGEventSetFlags(press, flags);
            post(press);
            held[n_held++] = m;
        }
    }
    CGEventSetFlags(down, flags);
    CGEventSetFlags(repeat, flags);
    CGEventSetFlags(up, flags);
    double period = 1000.0 / hz, start = now_ms();
    for (int i = 0; i < count; i++) {
        double sent = now_ms();
        if (log) fprintf(log, "%.3f\n", sent);
        if (tap) {
            post(down);
            post(up);
        } else {
            post(i == 0 ? down : repeat);
        }
        double wait = start + (i + 1) * period - now_ms();
        if (wait > 0) {
            struct timespec ts = { (time_t)(wait / 1000), (long)(((long long)(wait * 1000)) % 1000000) * 1000 };
            nanosleep(&ts, NULL);
        }
    }
    if (!tap) post(up);
    for (int h = n_held - 1; h >= 0; h--) {
        flags &= ~table[held[h]].flag;
        CGEventRef release = CGEventCreateKeyboardEvent(source, table[held[h]].code, false);
        CGEventSetFlags(release, flags);
        post(release);
    }
    if (log) fclose(log);
    printf("%d key events at %.0f Hz in %.2f s\n", count, hz, (now_ms() - start) / 1000.0);
    return 0;
}
