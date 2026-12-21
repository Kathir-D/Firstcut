// Posts real keyboard events through Quartz, the way a held key arrives: one key-down, then
// key-downs with the auto-repeat flag at a fixed rate, then the key-up. The app sees nothing
// it would not see from a person holding the key.
//
//   osascript -l JavaScript keys.js <keycode> <hz> <count> [cmd]
//   keycodes: 124 right arrow, 123 left arrow
ObjC.import('CoreGraphics');
ObjC.import('Foundation');
function run(argv) {
  const code = parseInt(argv[0], 10);
  const hz = parseFloat(argv[1]);
  const count = parseInt(argv[2], 10);
  const command = argv[3] === 'cmd';
  const source = $.CGEventSourceCreate($.kCGEventSourceStateHIDSystemState);
  const post = (down, repeat) => {
    const event = $.CGEventCreateKeyboardEvent(source, code, down);
    if (command) $.CGEventSetFlags(event, $.kCGEventFlagMaskCommand);
    if (repeat) $.CGEventSetIntegerValueField(event, $.kCGKeyboardEventAutorepeat, 1);
    $.CGEventPost($.kCGHIDEventTap, event);
  };
  const period = 1.0 / hz;
  const start = $.NSDate.date.timeIntervalSince1970;
  for (let i = 0; i < count; i++) {
    post(true, i > 0);
    const next = start + (i + 1) * period;
    const wait = next - $.NSDate.date.timeIntervalSince1970;
    if (wait > 0) delay(wait);
  }
  post(false, false);
  return `${count} key events at ${hz} Hz in ${($.NSDate.date.timeIntervalSince1970 - start).toFixed(2)} s`;
}
