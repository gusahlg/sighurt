// What Servo 0.7 lacks that pages count on, made up for in the page: a user script that runs in
// every top-level document before its own scripts (Servo 0.7 runs user scripts nowhere else, so
// a frame's document goes without). A page gains no power from it: everything here is what a
// page could do to itself. See `SERVO-0.7.md`, "What the page is helped with".
//
// 1. `MouseEvent.movementX` and `movementY`, which Servo 0.7 does not have (`undefined`, so a
//    drag that adds them up moves by NaN, and `if (e.movementX || e.movementY)` is never true):
//    the distance on the screen from the pointer's last move to this one, 0 for anything that
//    is no move.
// 2. `<input type=range>`, which Servo 0.7 draws and never moves: a press of the main button on
//    one sets it to where the pointer is, a drag moves it along, each change is an `input`
//    event and the release a `change` event, as other engines do it. A page that cancels the
//    `mousedown` keeps the slider to itself.
(function () {
  'use strict';
  if (window.top !== window) return;

  // References kept now, so a page that replaces them later changes nothing here.
  var define = Object.defineProperty;

  // Once in a window: a second <head> element in the document makes Servo run the user scripts
  // again, and the listeners below would be added again.
  if (Object.prototype.hasOwnProperty.call(window, '__sighurtCompat')) return;
  define(window, '__sighurtCompat', { value: true });
  var listen = window.addEventListener.bind(window);
  var descriptor = Object.getOwnPropertyDescriptor;

  // ── movementX, movementY ──────────────────────────────────────────────────────────────
  if (!('movementX' in MouseEvent.prototype)) {
    // Where the pointer was at its last move, and how far that move was from the one before.
    // A `pointermove` and the `mousemove` after it are one move: the same place, the same
    // distance. Read from the event itself, so a listener of the page's that was added before
    // this script's is told the same.
    var at = null;
    var by = [0, 0];
    var moved = function (e) {
      if (at === null) {
        at = [e.screenX, e.screenY];
      } else if (e.screenX !== at[0] || e.screenY !== at[1]) {
        by = [e.screenX - at[0], e.screenY - at[1]];
        at = [e.screenX, e.screenY];
      }
      return by;
    };
    var moves = function (e) {
      return e.isTrusted && (e.type === 'mousemove' || e.type === 'pointermove');
    };
    define(MouseEvent.prototype, 'movementX', {
      configurable: true,
      enumerable: true,
      get: function () { return moves(this) ? moved(this)[0] : 0; },
    });
    define(MouseEvent.prototype, 'movementY', {
      configurable: true,
      enumerable: true,
      get: function () { return moves(this) ? moved(this)[1] : 0; },
    });
    // Every move is noted, whether or not the page asks: the next one's distance is from it.
    listen('mousemove', moved, true);
    // A pointer that left and came back did not travel the way between.
    listen('mouseout', function (e) { if (e.relatedTarget === null) { at = null; by = [0, 0]; } }, true);
  }

  // ── <input type=range> ───────────────────────────────────────────────────────────────
  var value = descriptor(HTMLInputElement.prototype, 'value');
  var rect = Element.prototype.getBoundingClientRect;
  var dispatch = EventTarget.prototype.dispatchEvent;
  var number = function (text, otherwise) {
    var n = parseFloat(text);
    return isFinite(n) ? n : otherwise;
  };
  // The slider being dragged and the value it had when the drag began.
  var dragged = null;
  var before = '';

  function follow(input, e) {
    var box = rect.call(input);
    if (!(box.width > 0)) return;
    var min = number(input.min, 0);
    var max = number(input.max, 100);
    if (max < min) max = min;
    var step = input.step === 'any' ? 0 : number(input.step, 1);
    if (!(step > 0) && input.step !== 'any') step = 1;
    var part = Math.min(1, Math.max(0, (e.clientX - box.left) / box.width));
    if (getComputedStyle(input).direction === 'rtl') part = 1 - part;
    var to = min + part * (max - min);
    if (step > 0) to = min + Math.round((to - min) / step) * step;
    to = Math.min(max, Math.max(min, to));
    var text = String(parseFloat(to.toFixed(10)));
    if (text === value.get.call(input)) return;
    value.set.call(input, text);
    dispatch.call(input, new Event('input', { bubbles: true, composed: true }));
  }

  // After the page's own listeners (the bubbling phase, on the window), as a default action is.
  listen('mousedown', function (e) {
    var input = e.target;
    if (
      !e.isTrusted || e.button !== 0 || e.defaultPrevented ||
      !(input instanceof HTMLInputElement) || input.type !== 'range' ||
      input.disabled || input.readOnly
    ) return;
    dragged = input;
    before = value.get.call(input);
    follow(input, e);
  });
  listen('mousemove', function (e) {
    if (dragged !== null && e.isTrusted) follow(dragged, e);
  }, true);
  listen('mouseup', function (e) {
    if (dragged === null || !e.isTrusted || e.button !== 0) return;
    var input = dragged;
    dragged = null;
    if (value.get.call(input) !== before) {
      dispatch.call(input, new Event('change', { bubbles: true }));
    }
  }, true);
})();
