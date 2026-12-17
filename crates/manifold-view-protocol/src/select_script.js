function(post) {
  var KEY = '__mfSelect1', MAX_ITEMS = 10000, LABEL_MAX = 1000, WHERE_MS = 200, TYPE_MS = 1000;
  // Everything below is taken at install, before the page's own script: the host's `post` (the host binds it), and the
  // built-ins this script calls, so a later page script that replaces them changes nothing here.
  var uncurry = Function.prototype.bind.bind(Function.prototype.call);
  var win = window, top = win.parent === win;
  var winPost = win.postMessage, listen = win.addEventListener, later = win.setTimeout, unlater = win.clearTimeout;
  var styleOf = win.getComputedStyle, toFloat = win.parseFloat, isInt = Number.isInteger, isNum = Number.isFinite;
  var min = Math.min, max = Math.max;
  var indexSetter = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'selectedIndex').set;
  var dataOf = uncurry(Object.getOwnPropertyDescriptor(MessageEvent.prototype, 'data').get);
  var sourceOf = uncurry(Object.getOwnPropertyDescriptor(MessageEvent.prototype, 'source').get);
  var composedPath = uncurry(Event.prototype.composedPath), prevent = uncurry(Event.prototype.preventDefault);
  var rectOf = uncurry(Element.prototype.getBoundingClientRect), focusOn = uncurry(HTMLElement.prototype.focus);
  var queryAll = uncurry(Document.prototype.querySelectorAll), contains = uncurry(Node.prototype.contains);
  var dispatch = uncurry(EventTarget.prototype.dispatchEvent), replace = uncurry(String.prototype.replace);
  var slice = uncurry(String.prototype.slice), join = uncurry(Array.prototype.join);
  var NewEvent = Event;

  // This frame's one open list: {tok, el, els, posted}. Tokens are this document's own (the host keeps them per
  // frame) and start at a random 30-bit number, so an answer that outlives its document, or a guess, names nothing
  // in the next one.
  var seed = new Uint32Array(1);
  try { crypto.getRandomValues(seed); } catch (x) { seed[0] = Math.random() * 4294967296; }
  var next = (seed[0] & 0x3fffffff) + 1, own = null, observer = null, waiters = [], waiting = 0;

  // Each frame posts its own list to the host, so the embedding page never sees a label, the selection or an answer.
  // Only geometry crosses frames: a child asks its parent `where` and gets back its content box's origin and visible
  // clip in the top page's viewport (CSS pixels). A parent that lies misplaces the list; none that answers within
  // WHERE_MS leaves the child's own viewport as the place.
  var origin = function(cb, timedOut) {
    if (top) {
      cb({x: 0, y: 0, x0: 0, y0: 0, x1: win.innerWidth, y1: win.innerHeight});
      return;
    }
    waiters[waiters.length] = {cb: cb, timedOut: timedOut};
    if (waiting) return;
    waiting = later(function() {
      var w = waiters;
      waiters = [];
      waiting = 0;
      for (var i = 0; i < w.length; i++) w[i].timedOut();
    }, WHERE_MS);
    winPost.call(win.parent, {k: KEY, t: 'where'}, '*');
  };

  var arrived = function(d) {
    if (!isNum(d.x) || !isNum(d.y) || !isNum(d.x0) || !isNum(d.y0) || !isNum(d.x1) || !isNum(d.y1)) return;
    var w = waiters;
    unlater(waiting);
    waiters = [];
    waiting = 0;
    for (var i = 0; i < w.length; i++) w[i].cb(d);
  };

  // The iframe element of this document whose window is `w`, with its content box in this viewport (CSS pixels).
  var boxOf = function(w) {
    var frames = queryAll(document, 'iframe,frame');
    for (var i = 0; i < frames.length; i++) {
      var f = frames[i];
      if (f.contentWindow !== w) continue;
      var b = rectOf(f), cs = styleOf(f);
      var pl = toFloat(cs.paddingLeft) || 0, pt = toFloat(cs.paddingTop) || 0;
      return {x: b.left + f.clientLeft + pl, y: b.top + f.clientTop + pt,
              w: max(0, f.clientWidth - pl - (toFloat(cs.paddingRight) || 0)),
              h: max(0, f.clientHeight - pt - (toFloat(cs.paddingBottom) || 0))};
    }
    return null;
  };

  // A child's `where`: its content box here plus this frame's own origin and clip, answered to that child alone.
  var whereIs = function(src) {
    var box = src && boxOf(src);
    if (!box) return;
    origin(function(o) {
      var x = o.x + box.x, y = o.y + box.y;
      winPost.call(src, {k: KEY, t: 'at', x: x, y: y, x0: max(o.x0, x), y0: max(o.y0, y),
                         x1: min(o.x1, x + box.w), y1: min(o.y1, y + box.h)}, '*');
    }, function() {});
  };

  var closeOwn = function() {
    if (!own) return;
    var o = own;
    own = null;
    if (o.posted) post('close ' + o.tok);
  };

  var watch = function() {
    if (observer || !win.MutationObserver) return;
    observer = new MutationObserver(function() {
      if (own && !own.el.isConnected) closeOwn();
    });
    observer.observe(document, {childList: true, subtree: true});
  };

  // Posts the open once the frame's place in the top viewport is known (`o`), the rect moved there and held inside
  // the frame's visible clip. The text is `open <tok> <x> <y> <w> <h> <sel>` in physical pixels, then a line per item.
  var place = function(o, r, sel, items) {
    var d = win.devicePixelRatio || 1;
    var span = function(a, size, off, lo, hi) {
      var s = min(max(a + off, lo), hi), e = min(max(a + off + size, lo), hi);
      return [s, e - s];
    };
    var hx = span(r.left, r.width, o.x, o.x0, o.x1), hy = span(r.top, r.height, o.y, o.y0, o.y1);
    var lines = ['open ' + join([own.tok, hx[0] * d, hy[0] * d, hx[1] * d, hy[1] * d, sel], ' ')];
    for (var i = 0; i < items.length; i++) {
      lines[lines.length] = items[i].f + replace(slice(String(items[i].l), 0, LABEL_MAX), /[\r\n]+/g, ' ');
    }
    own.posted = true;
    post(join(lines, '\n'));
  };

  var openOwn = function(el) {
    closeOwn();
    var items = [], els = [], sel = -1;
    var add = function(o, inherited) {
      if (o.hidden || items.length >= MAX_ITEMS) return;
      if (o.selected) sel = items.length;
      items[items.length] = {f: o.disabled || inherited ? 'd' : 'o', l: o.label};
      els[els.length] = o;
    };
    for (var c = el.firstElementChild; c; c = c.nextElementSibling) {
      if (c.tagName === 'OPTION') {
        add(c, false);
      } else if (c.tagName === 'OPTGROUP') {
        if (items.length < MAX_ITEMS) { items[items.length] = {f: 'g', l: c.label}; els[els.length] = null; }
        for (var o = c.firstElementChild; o; o = o.nextElementSibling) {
          if (o.tagName === 'OPTION') add(o, c.disabled);
        }
      }
    }
    if (el.selectedIndex < 0) sel = -1;
    var r = rectOf(el), mine = own = {tok: next++, el: el, els: els, posted: false};
    watch();
    try { focusOn(el, {preventScroll: true}); } catch (x) {}
    origin(function(o) {
      if (own === mine) place(o, r, sel, items);
    }, function() {
      if (own === mine) place({x: 0, y: 0, x0: 0, y0: 0, x1: win.innerWidth, y1: win.innerHeight}, r, sel, items);
    });
  };

  // The select an opening event is aimed at, when this script handles it: a single-choice, enabled one. Lists with
  // `multiple` or `size > 1` are drawn inline by the engine and stay its own.
  var target = function(e) {
    var el = composedPath(e)[0] || e.target;
    if (!(el instanceof HTMLSelectElement)) return null;
    if (el.multiple || el.size > 1 || el.disabled) return null;
    return el;
  };

  // Stops the engine's own popup and opens ours. Only a real input counts (`isTrusted`); a page's own post of an open
  // has no channel on CEF and lacks the host's secret on WebView2 (spec "Forged opens").
  var opening = function(e) {
    var el = e.isTrusted && target(e);
    if (!el) return;
    prevent(e);
    if (e.type !== 'keypress' || !own || own.el !== el) openOwn(el);
  };

  // Type-ahead: a Space within TYPE_MS of a typed character on the same select is part of the search, as Chromium
  // reads it ("united s"), so it stays the engine's and opens nothing.
  var typed = null, typedAt = 0;
  var searching = function(e) { return typed !== null && typed === target(e) && e.timeStamp - typedAt < TYPE_MS; };

  listen.call(win, 'mousedown', function(e) { if (e.button === 0) opening(e); }, true);
  listen.call(win, 'keydown', function(e) {
    var k = e.key;
    if (k === ' ' && e.isTrusted && searching(e)) {
      typedAt = e.timeStamp;
      return;
    }
    if (e.isTrusted && typeof k === 'string' && k.length === 1 && k !== ' ' && !e.ctrlKey && !e.altKey && !e.metaKey) {
      typed = target(e);
      typedAt = e.timeStamp;
    }
    if (((k === 'ArrowDown' || k === 'ArrowUp') && e.altKey) || k === 'F4' || k === ' ') opening(e);
  }, true);
  listen.call(win, 'keypress', function(e) { if (e.key === ' ' && !searching(e)) opening(e); }, true);
  listen.call(win, 'pagehide', closeOwn, true);

  // Applies a pick to this frame's own select: the prototype's setter (a framework's value tracker sees a change),
  // then bubbling `input` and `change`, only when the selection moved.
  var apply = function(r, pick) {
    var o = r.els[pick];
    if (!o || o.disabled || !contains(r.el, o)) return;
    var was = r.el.selectedIndex;
    indexSetter.call(r.el, o.index);
    if (r.el.selectedIndex !== was) {
      dispatch(r.el, new NewEvent('input', {bubbles:true}));
      dispatch(r.el, new NewEvent('change', {bubbles:true}));
    }
  };

  // The host's answer for this frame's open list `tok` (it runs this in the frame itself). Cancel is a pick of -1.
  Object.defineProperty(win, '__mfSelectAnswer', {value: function(tok, pick) {
    if (!own || own.tok !== tok || !isInt(pick)) return;
    var r = own;
    own = null;
    if (pick >= 0) apply(r, pick);
  }});

  listen.call(win, 'message', function(e) {
    var d = dataOf(e);
    if (!d || typeof d !== 'object' || d.k !== KEY) return;
    var src = sourceOf(e);
    if (d.t === 'where') whereIs(src);
    else if (d.t === 'at' && !top && src === win.parent && waiting) arrived(d);
  });
}
