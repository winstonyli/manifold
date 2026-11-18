function(post) {
  var KEY = '__mfSelect1', MAX_ITEMS = 10000;
  var top = window.parent === window;
  // token -> where its answer goes: {win: null, el, els} for this frame's own select, {win, tok} for one a child
  // frame handed up (tokens are this frame's own, so a child can only answer a token it opened).
  var routes = {}, next = 1, own = 0, observer = null;
  var indexSetter = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'selectedIndex').set;

  var finite = function(n) { return typeof n === 'number' && isFinite(n); };

  // Sends a message up one level: the host from the top frame, the parent frame's script otherwise.
  var send = function(m) {
    if (!top) {
      m.k = KEY;
      window.parent.postMessage(m, '*');
    } else if (m.t === 'close') {
      post('close ' + m.tok);
    } else {
      var d = window.devicePixelRatio || 1;
      var lines = ['open ' + [m.tok, m.x * d, m.y * d, m.w * d, m.h * d, m.sel].join(' ')];
      for (var i = 0; i < m.items.length; i++) {
        lines.push(m.items[i].f + String(m.items[i].l).replace(/[\r\n]+/g, ' '));
      }
      post(lines.join('\n'));
    }
  };

  var closeOwn = function() {
    if (!own) return;
    var tok = own;
    own = 0;
    delete routes[tok];
    send({t: 'close', tok: tok});
  };

  var watch = function() {
    if (observer || !window.MutationObserver) return;
    observer = new MutationObserver(function() {
      var r = own && routes[own];
      if (r && !r.el.isConnected) closeOwn();
    });
    observer.observe(document, {childList: true, subtree: true});
  };

  var openOwn = function(el) {
    closeOwn();
    var items = [], els = [], sel = -1;
    var add = function(o, inherited) {
      if (o.hidden || items.length >= MAX_ITEMS) return;
      if (o.selected) sel = items.length;
      items.push({f: o.disabled || inherited ? 'd' : 'o', l: o.label});
      els.push(o);
    };
    for (var c = el.firstElementChild; c; c = c.nextElementSibling) {
      if (c.tagName === 'OPTION') {
        add(c, false);
      } else if (c.tagName === 'OPTGROUP') {
        if (items.length < MAX_ITEMS) { items.push({f: 'g', l: c.label}); els.push(null); }
        for (var o = c.firstElementChild; o; o = o.nextElementSibling) {
          if (o.tagName === 'OPTION') add(o, c.disabled);
        }
      }
    }
    if (el.selectedIndex < 0) sel = -1;
    var r = el.getBoundingClientRect(), tok = next++;
    routes[tok] = {win: null, el: el, els: els};
    own = tok;
    watch();
    try { el.focus({preventScroll: true}); } catch (x) {}
    send({t: 'open', tok: tok, x: r.left, y: r.top, w: r.width, h: r.height, sel: sel, items: items});
  };

  // The select an opening event is aimed at, when this script handles it: a single-choice, enabled one. Lists with
  // `multiple` or `size > 1` are drawn inline by the engine and stay its own.
  var target = function(e) {
    var el = e.composedPath ? e.composedPath()[0] : e.target;
    if (!(el instanceof HTMLSelectElement)) return null;
    if (el.multiple || el.size > 1 || el.disabled) return null;
    return el;
  };

  // Stops the engine's own popup and opens ours. Only a real input counts (`isTrusted`): a page cannot open a list.
  var opening = function(e) {
    var el = e.isTrusted && target(e);
    if (!el) return;
    e.preventDefault();
    if (e.type !== 'keypress' || !own || routes[own].el !== el) openOwn(el);
  };

  addEventListener('mousedown', function(e) { if (e.button === 0) opening(e); }, true);
  addEventListener('keydown', function(e) {
    if (((e.key === 'ArrowDown' || e.key === 'ArrowUp') && e.altKey) || e.key === 'F4' || e.key === ' ') opening(e);
  }, true);
  addEventListener('keypress', function(e) { if (e.key === ' ') opening(e); }, true);
  addEventListener('pagehide', closeOwn, true);

  // Applies a pick to this frame's own select: the prototype's setter (a framework's value tracker sees a change),
  // then bubbling `input` and `change`, only when the selection moved.
  var apply = function(r, pick) {
    var o = r.els[pick];
    if (!o || o.disabled || !r.el.contains(o)) return;
    var was = r.el.selectedIndex;
    indexSetter.call(r.el, o.index);
    if (r.el.selectedIndex !== was) {
      r.el.dispatchEvent(new Event('input', {bubbles:true}));
      r.el.dispatchEvent(new Event('change', {bubbles:true}));
    }
  };

  // An answer for `tok`: to this frame's select, or on down to the child that opened it. Cancel is a pick of -1.
  var answer = function(tok, pick) {
    var r = routes[tok];
    if (!r) return;
    delete routes[tok];
    if (tok === own) own = 0;
    if (r.win) {
      r.win.postMessage({k: KEY, t: 'answer', tok: r.tok, pick: pick}, '*');
    } else if (pick >= 0) {
      apply(r, pick);
    }
  };

  if (top) {
    Object.defineProperty(window, '__mfSelectAnswer', {value: answer});
  }

  // The iframe element of this document whose window is `w`, with its content box in this viewport (CSS pixels).
  var boxOf = function(w) {
    var frames = document.querySelectorAll('iframe,frame');
    for (var i = 0; i < frames.length; i++) {
      var f = frames[i];
      if (f.contentWindow !== w) continue;
      var b = f.getBoundingClientRect(), cs = getComputedStyle(f);
      var pl = parseFloat(cs.paddingLeft) || 0, pt = parseFloat(cs.paddingTop) || 0;
      return {x: b.left + f.clientLeft + pl, y: b.top + f.clientTop + pt,
              w: Math.max(0, f.clientWidth - pl - (parseFloat(cs.paddingRight) || 0)),
              h: Math.max(0, f.clientHeight - pt - (parseFloat(cs.paddingBottom) || 0))};
    }
    return null;
  };

  // Ends the route a child's token `ctok` from window `src` has here, telling the level above.
  var dropFrom = function(src, ctok) {
    for (var tok in routes) {
      if (routes[tok].win === src && routes[tok].tok === ctok) {
        delete routes[tok];
        send({t: 'close', tok: +tok});
      }
    }
  };

  // A child frame's open or close, forwarded up under this frame's own token with the rect moved into this viewport
  // and held inside the child's box. Anything malformed, or from a window that is not a child here, is dropped.
  var fromChild = function(d, src) {
    if (!src || !Number.isInteger(d.tok)) return;
    if (d.t === 'close') {
      dropFrom(src, d.tok);
      return;
    }
    var box = boxOf(src);
    if (!box || d.t !== 'open' || !finite(d.x) || !finite(d.y) || !finite(d.w) || !finite(d.h) ||
        !Number.isInteger(d.sel) || !Array.isArray(d.items)) return;
    var items = [];
    for (var i = 0; i < d.items.length && i < MAX_ITEMS; i++) {
      var it = d.items[i];
      if (!it || (it.f !== 'g' && it.f !== 'd' && it.f !== 'o') || typeof it.l !== 'string') return;
      items.push({f: it.f, l: it.l});
    }
    var clamp = function(v, lo, size) { return Math.min(Math.max(v, lo), lo + size); };
    var x0 = clamp(box.x + d.x, box.x, box.w), x1 = clamp(box.x + d.x + d.w, box.x, box.w);
    var y0 = clamp(box.y + d.y, box.y, box.h), y1 = clamp(box.y + d.y + d.h, box.y, box.h);
    dropFrom(src, d.tok);
    var tok = next++;
    routes[tok] = {win: src, tok: d.tok};
    send({t: 'open', tok: tok, x: x0, y: y0, w: x1 - x0, h: y1 - y0, sel: d.sel, items: items});
  };

  addEventListener('message', function(e) {
    var d = e.data;
    if (!d || typeof d !== 'object' || d.k !== KEY) return;
    if (d.t === 'answer') {
      if (!top && e.source === window.parent && Number.isInteger(d.tok) && Number.isInteger(d.pick)) {
        answer(d.tok, d.pick);
      }
    } else {
      fromChild(d, e.source);
    }
  });
}
