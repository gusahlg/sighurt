/*
 * Sighurt link-hint targets. This file is an expression: its value is a JSON string.
 * Rust replaces each placeholder token from sighurt_api and from the per-process slot name.
 * Adapters evaluate it in the world extract.js runs in, so ids come from the same WeakMap
 * and the same reverse Map of WeakRefs, and action scripts find the nodes it reports.
 *
 * A target is something one can activate that the user can see now: the element's first
 * client rectangle cut to its frame's viewport and to every enclosing frame's (at least
 * 1 x 1 CSS pixel left), and not covered. elementFromPoint of the element's own document or
 * shadow root, at the middle of the visible part and then at its top-left corner, must give
 * the element, something inside it, or a label of it; and for an element in a frame, each
 * enclosing document must give the frame element at that point.
 *
 * The walk is an explicit stack of sibling cursors, so a deep document cannot overflow the
 * stack. Open shadow roots and same-origin frames are walked; closed roots and cross-origin
 * frames are not readable from here. At most MAX_NODES * 2 elements are visited and
 * TIME_BUDGET_MS spent; past that, or past MAX_HINT_TARGETS targets, the answer is truncated.
 *
 * Ids: an element that has one keeps it. A new one takes state.next++, goes in state.ids, and
 * gets a WeakRef in state.rev and an entry in state.order, which is how extract.js prunes and
 * evicts its own. This script adds at most MAX_HINT_TARGETS entries beyond extract.js's cap
 * of MAX_NODES * 2 and never evicts: past that the target is skipped and the answer truncated.
 *
 * Pictures: a visible <img> (a box of at least 8 x 8 CSS pixels) whose currentSrc, else src, is
 * an absolute http:, https: or data: address within MAX_STRING_BYTES is a target of kind "image"
 * whose "href" is that address, even when the <img> is also a candidate or inside a link (one
 * node may then be two targets, of different kinds). At most 100 are collected, apart from the
 * others, and they come after them, in document order, in what room is left; pictures left out
 * do not make the answer truncated.
 *
 * Records are null-prototype objects and the JSON is assembled by hand with the
 * JSON.stringify captured at the start, so a page that pollutes prototypes cannot change it.
 * Output, in CSS pixels of the top-level viewport:
 * {"viewport":[w,h],"truncated":b,"targets":[{"id":n,"kind":"link|button|field|other|image",
 * "rect":[x,y,w,h],"href":"..."}]}
 */
(function () {
  "use strict";
  var MAX_NODES = __SIGHURT_MAX_NODES__;
  var MAX_STRING_BYTES = __SIGHURT_MAX_STRING_BYTES__;
  var MAX_HINT_TARGETS = __SIGHURT_MAX_HINT_TARGETS__;
  var TIME_BUDGET_MS = __SIGHURT_TIME_BUDGET_MS__;
  var STATE_KEY = __SIGHURT_STATE_KEY__;
  var MAX_VISITS = MAX_NODES * 2;
  var REV_CAP = MAX_NODES * 2;
  var HINT_REV_CAP = REV_CAP + MAX_HINT_TARGETS;
  var MAX_FRAME_DEPTH = 8;
  // Pictures are collected apart and come last, so they never take a link's place.
  var MAX_IMAGES = __SIGHURT_MAX_HINT_PICTURES__;
  var MIN_IMAGE_SIDE = 8;

  var create = Object.create;
  var getOwn = Object.getOwnPropertyDescriptor;
  var defineProp = Object.defineProperty;
  var stringify = JSON.stringify;
  var toStr = String;
  var parseInteger = parseInt;
  var floor = Math.floor;
  var round = Math.round;
  var UrlCtor = (typeof URL === "function") ? URL : null;
  var WeakRefCtor = (typeof WeakRef === "function") ? WeakRef : null;
  var wmGet = WeakMap.prototype.get;
  var wmSet = WeakMap.prototype.set;
  var mapGet = Map.prototype.get;
  var mapSet = Map.prototype.set;
  var mapDelete = Map.prototype.delete;
  var mapForEach = Map.prototype.forEach;
  var arrJoin = Array.prototype.join;
  var mapSizeGet = null;
  try {
    var sizeDesc = getOwn(Map.prototype, "size");
    if (sizeDesc && typeof sizeDesc.get === "function") mapSizeGet = sizeDesc.get;
  } catch (sizeErr) { mapSizeGet = null; }
  var elMatches = null, elGetAttr = null, elGetRects = null;
  try {
    if (typeof Element === "function") {
      var d1 = getOwn(Element.prototype, "matches");
      if (d1 && typeof d1.value === "function") elMatches = d1.value;
      var d2 = getOwn(Element.prototype, "getAttribute");
      if (d2 && typeof d2.value === "function") elGetAttr = d2.value;
      var d3 = getOwn(Element.prototype, "getClientRects");
      if (d3 && typeof d3.value === "function") elGetRects = d3.value;
    }
  } catch (protoErr) { /* the helpers fall back to the element's own methods */ }
  var getStyle = (typeof getComputedStyle === "function") ? getComputedStyle : null;

  var perf = (typeof performance !== "undefined") ? performance : null;
  var perfNow = perf && perf.now;
  var dateNow = Date.now;
  function now() {
    if (perf && typeof perfNow === "function") {
      try { return perfNow.call(perf); } catch (e) { /* fall through */ }
    }
    try { return dateNow.call(Date); } catch (e2) { return 0; }
  }

  function blank() { return create(null); }

  function asString(value) {
    if (typeof value === "string") return value;
    if (value == null) return "";
    try { return toStr(value); } catch (e) { return ""; }
  }

  function lowerAscii(text) {
    var out = "";
    for (var i = 0; i < text.length; i++) {
      var code = text.charCodeAt(i);
      if (code >= 65 && code <= 90) out += String.fromCharCode(code + 32);
      else out += text.charAt(i);
    }
    return out;
  }

  function trimAscii(text) {
    var a = 0, b = text.length;
    while (a < b && text.charCodeAt(a) <= 32) a++;
    while (b > a && text.charCodeAt(b - 1) <= 32) b--;
    return text.substring(a, b);
  }

  function utf8Len(text) {
    var n = 0;
    for (var i = 0; i < text.length; i++) {
      var c = text.charCodeAt(i);
      if (c < 0x80) n += 1;
      else if (c < 0x800) n += 2;
      else if (c >= 0xd800 && c <= 0xdbff && i + 1 < text.length) { n += 4; i++; }
      else n += 3;
    }
    return n;
  }

  function finite(n) { return typeof n === "number" && n === n && n !== Infinity && n !== -Infinity; }

  // A JSON number: finite, rounded to hundredths, never an exponent.
  function num(n) {
    if (!finite(n)) return "0";
    n = round(n * 100) / 100;
    if (n > 1e9) n = 1e9;
    if (n < -1e9) n = -1e9;
    return toStr(n === 0 ? 0 : n);
  }

  function attr(el, name) {
    try {
      var fn = elGetAttr;
      if (typeof fn !== "function") fn = el.getAttribute;
      var v = fn.call(el, name);
      return v == null ? null : asString(v);
    } catch (e) { return null; }
  }

  function loadState(key) {
    var slot = null;
    try { slot = getOwn(globalThis, key); } catch (e) { slot = null; }
    var existing = slot && slot.value;
    if (existing && existing.ids && existing.rev && typeof existing.next === "number") {
      if (!existing.order) {
        existing.order = [];
        existing.orderAt = 0;
        existing.nrev = 0;
        try {
          mapForEach.call(existing.rev, function (ref, id) {
            var weak = false;
            try { weak = typeof WeakRef === "function" && ref instanceof WeakRef; }
            catch (err) { weak = false; }
            if (!weak) {
              try { mapDelete.call(existing.rev, id); } catch (drop) { /* leave it */ }
              return;
            }
            existing.order[existing.order.length] = id;
            existing.nrev++;
          });
        } catch (walk) { /* the map is not iterable; actions miss */ }
      }
      if (typeof existing.orderAt !== "number") existing.orderAt = 0;
      if (typeof existing.nrev !== "number") existing.nrev = 0;
      return existing;
    }
    var created = blank();
    created.ids = new WeakMap();
    created.rev = new Map();
    created.next = 1;
    created.order = [];
    created.orderAt = 0;
    created.nrev = 0;
    try {
      defineProp(globalThis, key, {
        value: created, enumerable: false, writable: false, configurable: false
      });
    } catch (e2) { /* the page won the race on this unguessable name */ }
    var again = null;
    try { again = getOwn(globalThis, key); } catch (e3) { again = null; }
    return (again && again.value) || created;
  }

  var state = loadState(STATE_KEY);

  function revSize() {
    if (typeof mapSizeGet === "function") {
      try {
        var n = mapSizeGet.call(state.rev);
        if (typeof n === "number" && n === n && n >= 0 && n !== Infinity) return n;
      } catch (e) { /* fall through */ }
    }
    return typeof state.nrev === "number" ? state.nrev : 0;
  }

  // The element's id, or -1 when it has none and the reverse map has no room for one.
  function idFor(el) {
    if (!WeakRefCtor) return -1;
    var existing;
    try { existing = wmGet.call(state.ids, el); } catch (e) { existing = undefined; }
    var isNew = existing === undefined;
    var id = isNew ? state.next : existing;
    if (typeof id !== "number" || id !== id) return -1;
    if (!isNew) {
      var held = null;
      try { held = mapGet.call(state.rev, id); } catch (e2) { held = null; }
      if (held) return id;
    }
    if (revSize() >= HINT_REV_CAP) return -1;
    var ref = null;
    try { ref = new WeakRefCtor(el); } catch (e3) { return -1; }
    if (isNew) {
      try { wmSet.call(state.ids, el, id); } catch (e4) { return -1; }
      state.next = id + 1;
    }
    try { mapSet.call(state.rev, id, ref); } catch (e5) { return -1; }
    try { state.order[state.order.length] = id; } catch (e6) { /* the map entry stands */ }
    state.nrev = revSize() + (typeof mapSizeGet === "function" ? 0 : 1);
    return id;
  }

  // What the element is for a hint, or null when it is no candidate.
  function classify(el, tag) {
    if ((tag === "a" || tag === "area") && attr(el, "href") !== null) return "link";
    if (tag === "button" || tag === "summary") return "button";
    if (tag === "input") {
      var type = "";
      try { type = lowerAscii(asString(el.type)); } catch (e) { type = ""; }
      if (!type) type = lowerAscii(asString(attr(el, "type")));
      if (type === "hidden") return null;
      if (type === "button" || type === "submit" || type === "reset" || type === "image") return "button";
      if (type === "checkbox" || type === "radio" || type === "file" || type === "range" || type === "color") return "other";
      return "field";
    }
    if (tag === "textarea") return "field";
    if (tag === "select") return "other";
    var ce = attr(el, "contenteditable");
    if (ce !== null && lowerAscii(trimAscii(ce)) !== "false") return "field";
    var role = attr(el, "role");
    if (role !== null) {
      role = lowerAscii(trimAscii(role));
      var sp = role.indexOf(" ");
      if (sp >= 0) role = role.substring(0, sp);
      if (role === "button") return "button";
      if (role === "textbox") return "field";
      if (role === "link" || role === "checkbox" || role === "radio" || role === "switch" ||
          role === "tab" || role === "menuitem" || role === "option" || role === "combobox") return "other";
    }
    if (attr(el, "onclick") !== null) return "other";
    var tab = attr(el, "tabindex");
    if (tab !== null) {
      var t = parseInteger(tab, 10);
      if (t === t && t !== -1) return "other";
    }
    return null;
  }

  function disabled(el) {
    try {
      var fn = elMatches;
      if (typeof fn !== "function") fn = el.matches;
      if (fn.call(el, ":disabled") === true) return true;
    } catch (e) { return true; }
    return attr(el, "aria-disabled") === "true";
  }

  // Whether `hit` (what elementFromPoint gave) is the element, inside it, or its label.
  function reaches(el, hit) {
    if (!hit) return false;
    if (hit === el) return true;
    try { if (el.contains(hit)) return true; } catch (e) { /* fall through */ }
    var a = hit;
    for (var i = 0; i < 6 && a; i++) {
      var tag = "";
      try { tag = lowerAscii(asString(a.localName)); } catch (e2) { return false; }
      if (tag === "label") {
        try { return a.control === el; } catch (e3) { return false; }
      }
      try { a = a.parentNode; } catch (e4) { return false; }
    }
    return false;
  }

  function seenAt(ctx, el, px, py) {
    var chain = ctx.chain;
    for (var i = 0; i < chain.length; i++) {
      var c = chain[i];
      var h = null;
      try { h = c.root.elementFromPoint(px - c.ox, py - c.oy); } catch (e) { return false; }
      if (h !== c.el) return false;
    }
    var hit = null;
    try { hit = ctx.root.elementFromPoint(px - ctx.ox, py - ctx.oy); } catch (e2) { return false; }
    return reaches(el, hit);
  }

  function rectOf(el) {
    try {
      var fn = elGetRects;
      if (typeof fn !== "function") fn = el.getClientRects;
      var list = fn.call(el);
      if (!list || !(list.length >= 1)) return null;
      var r = list[0];
      if (!r || !finite(r.left) || !finite(r.top) || !finite(r.width) || !finite(r.height)) return null;
      return r;
    } catch (e) { return null; }
  }

  var targets = [];
  var pics = [];
  var truncated = false;
  var stop = false;

  // The picture's current source if it is an absolute http:, https: or data: address within
  // the bound, else null.
  function pictureSource(el) {
    var src = "";
    try { src = asString(el.currentSrc); } catch (e) { src = ""; }
    if (!src) {
      try { src = asString(el.src); } catch (e2) { src = ""; }
    }
    if (!src) return null;
    var head = lowerAscii(src.substring(0, 8));
    if (head.indexOf("http://") !== 0 && head.indexOf("https://") !== 0 &&
        head.indexOf("data:") !== 0) return null;
    if (utf8Len(src) > MAX_STRING_BYTES) return null;
    return src;
  }

  function candidate(ctx, el, kind) {
    var r = rectOf(el);
    if (!r) return;
    var picture = null;
    if (kind === "image") {
      if (r.width < MIN_IMAGE_SIDE || r.height < MIN_IMAGE_SIDE) return;
      picture = pictureSource(el);
      if (picture === null) return;
    }
    var x0 = r.left + ctx.ox, y0 = r.top + ctx.oy;
    var x1 = x0 + r.width, y1 = y0 + r.height;
    if (x0 < ctx.cl) x0 = ctx.cl;
    if (y0 < ctx.ct) y0 = ctx.ct;
    if (x1 > ctx.cr) x1 = ctx.cr;
    if (y1 > ctx.cb) y1 = ctx.cb;
    var w = x1 - x0, h = y1 - y0;
    if (!(w >= 1) || !(h >= 1)) return;
    if (disabled(el)) return;
    if (!seenAt(ctx, el, x0 + w / 2, y0 + h / 2) && !seenAt(ctx, el, x0 + 0.5, y0 + 0.5)) return;
    var href = picture;
    if (kind === "link") {
      var raw = attr(el, "href");
      try {
        var base = el.ownerDocument && el.ownerDocument.baseURI;
        if (raw !== null && UrlCtor) href = asString(new UrlCtor(raw, base).href);
      } catch (e) { href = null; }
      if (href !== null && utf8Len(href) > MAX_STRING_BYTES) href = null;
    }
    var list = targets;
    if (kind === "image") {
      list = pics;
      if (pics.length >= MAX_IMAGES) return;
    } else if (targets.length >= MAX_HINT_TARGETS) { truncated = true; stop = true; return; }
    var id = idFor(el);
    if (id < 0) { truncated = true; if (kind !== "image") stop = true; return; }
    var parts = ['{"id":', num(id), ',"kind":"', kind, '","rect":[', num(x0), ",", num(y0), ",",
      num(w), ",", num(h), "]"];
    if (href !== null) parts[parts.length] = ',"href":' + stringify(href);
    parts[parts.length] = "}";
    list[list.length] = arrJoin.call(parts, "");
  }

  function frameCtx(ctx, el) {
    if (ctx.depth >= MAX_FRAME_DEPTH) return null;
    var doc = null;
    try { doc = el.contentDocument; } catch (e) { doc = null; }
    if (!doc) return null;
    var win = null, root = null;
    try { win = doc.defaultView; root = doc.documentElement; } catch (e2) { return null; }
    if (!win || !root) return null;
    var r = rectOf(el);
    if (!r) return null;
    var iw = win.innerWidth, ih = win.innerHeight;
    if (!finite(iw) || !finite(ih) || iw <= 0 || ih <= 0) return null;
    var fx = r.left + ctx.ox, fy = r.top + ctx.oy;
    try {
      fx += el.clientLeft || 0;
      fy += el.clientTop || 0;
      if (getStyle) {
        var cs = getStyle(el);
        var pl = parseFloat(cs.paddingLeft), pt = parseFloat(cs.paddingTop);
        if (finite(pl)) fx += pl;
        if (finite(pt)) fy += pt;
      }
    } catch (e3) { /* borders and padding are a best effort */ }
    var next = blank();
    next.root = doc;
    next.ox = fx;
    next.oy = fy;
    next.cl = ctx.cl > fx ? ctx.cl : fx;
    next.ct = ctx.ct > fy ? ctx.ct : fy;
    next.cr = ctx.cr < fx + iw ? ctx.cr : fx + iw;
    next.cb = ctx.cb < fy + ih ? ctx.cb : fy + ih;
    next.chain = ctx.chain.concat([{ root: ctx.root, el: el, ox: ctx.ox, oy: ctx.oy }]);
    next.depth = ctx.depth + 1;
    next.first = root;
    return next;
  }

  function walk(top) {
    var jobs = [top];
    var visits = 0;
    var started = now();
    while (jobs.length > 0 && !stop) {
      var job = jobs[jobs.length - 1];
      var el = job.next;
      if (!el) { jobs.length--; continue; }
      try { job.next = el.nextElementSibling; } catch (e) { job.next = null; }
      if (visits >= MAX_VISITS) { truncated = true; break; }
      visits++;
      if ((visits & 31) === 0 && now() - started > TIME_BUDGET_MS) { truncated = true; break; }
      var ctx = job.ctx;
      var tag = "";
      try { tag = lowerAscii(asString(el.localName)); } catch (e2) { continue; }
      var isFrame = tag === "iframe" || tag === "frame";
      if (!isFrame) {
        var kind = classify(el, tag);
        if (kind) candidate(ctx, el, kind);
        if (!stop && tag === "img") candidate(ctx, el, "image");
        if (stop) break;
      }
      // Pushed in reverse of document order: light children, then the frame, then shadow.
      var light = null;
      try { light = el.firstElementChild; } catch (e3) { light = null; }
      if (light) jobs[jobs.length] = { next: light, ctx: ctx };
      if (isFrame) {
        var fctx = frameCtx(ctx, el);
        if (fctx) jobs[jobs.length] = { next: fctx.first, ctx: fctx };
      }
      var shadow = null;
      try { shadow = el.shadowRoot; } catch (e4) { shadow = null; }
      if (shadow) {
        var first = null;
        try { first = shadow.firstElementChild; } catch (e5) { first = null; }
        if (first) {
          var sctx = blank();
          sctx.root = shadow;
          sctx.ox = ctx.ox; sctx.oy = ctx.oy;
          sctx.cl = ctx.cl; sctx.ct = ctx.ct; sctx.cr = ctx.cr; sctx.cb = ctx.cb;
          sctx.chain = ctx.chain;
          sctx.depth = ctx.depth;
          jobs[jobs.length] = { next: first, ctx: sctx };
        }
      }
    }
  }

  var vw = 0, vh = 0;
  try { vw = globalThis.innerWidth; vh = globalThis.innerHeight; } catch (e) { vw = 0; vh = 0; }
  if (finite(vw) && finite(vh) && vw > 0 && vh > 0) {
    var doc = null, rootEl = null;
    try { doc = globalThis.document; rootEl = doc && doc.documentElement; } catch (e2) { rootEl = null; }
    if (rootEl && WeakRefCtor) {
      var ctx0 = blank();
      ctx0.root = doc;
      ctx0.ox = 0; ctx0.oy = 0;
      ctx0.cl = 0; ctx0.ct = 0; ctx0.cr = vw; ctx0.cb = vh;
      ctx0.chain = [];
      ctx0.depth = 0;
      var job0 = blank();
      job0.next = rootEl;
      job0.ctx = ctx0;
      walk(job0);
    }
  } else {
    vw = 0; vh = 0;
  }
  // Pictures fill what room the other targets leave. Leaving some out does not make the answer
  // truncated: that is about what one can click, and the core says by itself that it labelled
  // only the first pictures when it got as many as it can get.
  var room = MAX_HINT_TARGETS - targets.length;
  if (pics.length > room) pics.length = room;
  for (var pi = 0; pi < pics.length; pi++) targets[targets.length] = pics[pi];
  return '{"viewport":[' + num(vw) + "," + num(vh) + '],"truncated":' + (truncated ? "true" : "false") +
    ',"targets":[' + arrJoin.call(targets, ",") + "]}";
})()
