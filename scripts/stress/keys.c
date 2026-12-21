// Posts real keyboard events through Quartz at a steady rate, the way a held or tapped key
// arrives. A compiled helper, because a JavaScript-for-Automation loop could not keep the rate:
// its bridge calls bunched the presses 0.3 ms to 120 ms apart.
//
//   keys <keycode> <hz> <count> [cmd|-] [repeat|tap] [send log]
//   keycodes: 124 right arrow, 123 left arrow, 12 Q
//
// `repeat` (the default) is what a held key sends: one key-down, then key-downs flagged as
// auto-repeat, then the key-up. `tap` is a key-down and key-up per press. The send log is one
// epoch-millisecond time per key, for the key-to-screen latency in analyze.py.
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

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: keys <keycode> <hz> <count> [cmd|-] [repeat|tap] [send log]\n");
        return 2;
    }
    CGKeyCode code = (CGKeyCode)atoi(argv[1]);
    double hz = atof(argv[2]);
    int count = atoi(argv[3]);
    int command = argc > 4 && strcmp(argv[4], "cmd") == 0;
    int tap = argc > 5 && strcmp(argv[5], "tap") == 0;
    FILE *log = argc > 6 ? fopen(argv[6], "w") : NULL;
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
    CGEventRef down = CGEventCreateKeyboardEvent(source, code, true);
    CGEventRef repeat = CGEventCreateKeyboardEvent(source, code, true);
    CGEventRef up = CGEventCreateKeyboardEvent(source, code, false);
    if (!down || !repeat || !up) return 1;
    CGEventSetIntegerValueField(repeat, kCGKeyboardEventAutorepeat, 1);
    // A modifier is a key of its own. Setting only the Command flag on the events latched it in
    // the system's keyboard state, and every later arrow arrived as Cmd+arrow (a batch jump). So
    // Command is pressed and released like a person does it, and every plain event carries no
    // modifier flags at all.
    CGEventRef command_down = CGEventCreateKeyboardEvent(source, 55, true);
    CGEventRef command_up = CGEventCreateKeyboardEvent(source, 55, false);
    if (!command_down || !command_up) return 1;
    CGEventSetFlags(command_down, kCGEventFlagMaskCommand);
    CGEventSetFlags(command_up, 0);
    CGEventFlags flags = command ? kCGEventFlagMaskCommand : 0;
    CGEventSetFlags(down, flags);
    CGEventSetFlags(repeat, flags);
    CGEventSetFlags(up, flags);
    if (command) CGEventPost(kCGHIDEventTap, command_down);
    double period = 1000.0 / hz, start = now_ms();
    for (int i = 0; i < count; i++) {
        double sent = now_ms();
        if (log) fprintf(log, "%.3f\n", sent);
        if (tap) {
            CGEventPost(kCGHIDEventTap, down);
            CGEventPost(kCGHIDEventTap, up);
        } else {
            CGEventPost(kCGHIDEventTap, i == 0 ? down : repeat);
        }
        double wait = start + (i + 1) * period - now_ms();
        if (wait > 0) {
            struct timespec ts = { (time_t)(wait / 1000), (long)(((long long)(wait * 1000)) % 1000000) * 1000 };
            nanosleep(&ts, NULL);
        }
    }
    if (!tap) CGEventPost(kCGHIDEventTap, up);
    CGEventPost(kCGHIDEventTap, command_up);
    if (log) fclose(log);
    printf("%d key events at %.0f Hz in %.2f s\n", count, hz, (now_ms() - start) / 1000.0);
    return 0;
}
