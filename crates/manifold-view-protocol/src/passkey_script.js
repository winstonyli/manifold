function(post, secret) {
  'use strict';
  // A function of the host's `post` (the host binds it) and its per-webview token, installed in every frame before the
  // page's own script. Everything below is taken at install: the built-ins this script calls, so a later page script
  // that replaces them changes nothing here. The jar passkeys plan, Task 1, states what it does.
  if (typeof PublicKeyCredential === 'undefined' || typeof CredentialsContainer === 'undefined') return;
  if (typeof AbortSignal === 'undefined' || typeof DOMException === 'undefined') return;
  var win = window;
  if (Object.getOwnPropertyDescriptor(win, '__mfPasskeyAnswer')) return;

  var LABEL_MAX = 1000, POST_MAX = 131072, USER_ID_MAX = 64, ID_MAX = 1023, LIST_MAX = 64;
  var PARAMS_MAX = 4096, TIMEOUT_MIN = 10000, TIMEOUT_MAX = 600000, ENFORCE_MAX = 4294967295, TWO32 = 4294967296;

  var uncurry = Function.prototype.bind.bind(Function.prototype.call);
  var apply = Reflect.apply, define = Object.defineProperty, descOf = Object.getOwnPropertyDescriptor;
  var protoOf = Object.getPrototypeOf, make = Object.create, isArray = Array.isArray, isView = ArrayBuffer.isView;
  var Bytes = Uint8Array, NativePromise = Promise, Wrap = Proxy, Err = TypeError, Exception = DOMException;
  var Weak = WeakMap, Container = CredentialsContainer, PKC = PublicKeyCredential;
  var stringify = JSON.stringify, parse = JSON.parse, atobN = atob, btoaN = btoa, later = setTimeout;
  var unlater = clearTimeout, getRandom = crypto.getRandomValues, rng = crypto, loc = location;
  var fromCode = String.fromCharCode, toNumber = Number, finite = toNumber.isFinite;
  var trunc = Math.trunc, min = Math.min, max = Math.max;
  var hasOwn = uncurry(Object.prototype.hasOwnProperty), isProto = uncurry(Object.prototype.isPrototypeOf);
  var codeAt = uncurry(String.prototype.charCodeAt), slice = uncurry(String.prototype.slice);
  var indexOf = uncurry(String.prototype.indexOf), joinList = uncurry(Array.prototype.join);
  var push = uncurry(Array.prototype.push), wmGet = uncurry(Weak.prototype.get), wmSet = uncurry(Weak.prototype.set);
  var addListener = uncurry(EventTarget.prototype.addEventListener);
  var removeListener = uncurry(EventTarget.prototype.removeEventListener);
  var getter = function(proto, name) {
    var d = descOf(proto, name);
    return d && d.get ? uncurry(d.get) : null;
  };
  var TA = protoOf(Bytes.prototype);
  var taBuffer = getter(TA, 'buffer'), taOffset = getter(TA, 'byteOffset'), taLen = getter(TA, 'byteLength');
  var dvBuffer = getter(DataView.prototype, 'buffer'), dvOffset = getter(DataView.prototype, 'byteOffset');
  var dvLen = getter(DataView.prototype, 'byteLength'), bufLen = getter(ArrayBuffer.prototype, 'byteLength');
  var sabLen = typeof SharedArrayBuffer === 'undefined' ? null : getter(SharedArrayBuffer.prototype, 'byteLength');
  var abortedOf = getter(AbortSignal.prototype, 'aborted'), reasonOf = getter(AbortSignal.prototype, 'reason');
  var ABORTED = apply(AbortSignal.abort, AbortSignal, []);
  var SHAPE = {};
  var MESSAGE = 'The operation either timed out or was not allowed.';
  var SIGNAL_MESSAGE = "Failed to read the 'signal' property: it is not of type 'AbortSignal'.";
  var ALPHA = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_', HEX = '0123456789abcdef';
  var MEDIATIONS = ['silent', 'optional', 'conditional', 'required', 'immediate'];

  // The one function that reaches the host's token. Its argument is always a primitive string, and the whole line is
  // built before `post` runs, so no page code runs beneath it.
  var lead = secret ? secret + ' ' : '';
  var send = function(body) {
    var wire = lead + body;
    try { post(wire); return true; } catch (x) { return false; }
  };

  var rejected = function(e) { return new NativePromise(function(resolve, reject) { reject(e); }); };
  var resolved = function(v) { return new NativePromise(function(resolve) { resolve(v); }); };
  var fail = function(name) { return rejected(new Exception(MESSAGE, name)); };
  var isObj = function(x) { return (typeof x === 'object' && x !== null) || typeof x === 'function'; };
  var own = function(o, k) { return hasOwn(o, k) ? o[k] : undefined; };
  var shape = function() { throw SHAPE; };
  var str = function(x) { return `${x}`; };

  // Strict unpadded base64url, the routing's own rule: the decoded length, or -1.
  var b64Len = function(s) {
    if (typeof s !== 'string') return -1;
    var n = s.length, r = n % 4, last = 0;
    if (r === 1) return -1;
    for (var i = 0; i < n; i++) {
      last = indexOf(ALPHA, s[i]);
      if (last < 0) return -1;
    }
    if ((r === 2 && (last & 15) !== 0) || (r === 3 && (last & 3) !== 0)) return -1;
    return (n >> 2) * 3 + (r === 0 ? 0 : r - 1);
  };
  var enc = function(b) {
    var bin = '', out = '', n = taLen(b);
    for (var i = 0; i < n; i++) bin += fromCode(b[i]);
    var std = btoaN(bin);
    for (var j = 0; j < std.length; j++) {
      var ch = std[j];
      if (ch === '+') out += '-';
      else if (ch === '/') out += '_';
      else if (ch !== '=') out += ch;
    }
    return out;
  };
  var dec = function(s) {
    if (b64Len(s) < 0) throw new Err('bad field');
    var std = '';
    for (var i = 0; i < s.length; i++) std += s[i] === '-' ? '+' : s[i] === '_' ? '/' : s[i];
    while (std.length % 4 !== 0) std += '=';
    var bin = atobN(std), out = new Bytes(bin.length);
    for (var j = 0; j < bin.length; j++) out[j] = codeAt(bin, j);
    return taBuffer(out);
  };
  var copyBuffer = function(buf) { return taBuffer(new Bytes(new Bytes(buf))); };
  var newToken = function() {
    var b = new Bytes(8), t = '';
    apply(getRandom, rng, [b]);
    for (var i = 0; i < 8; i++) t += HEX[b[i] >> 4] + HEX[b[i] & 15];
    return t;
  };

  // A BufferSource is a view, or anything the ArrayBuffer length getter accepts (another realm's buffer too); a view
  // over a SharedArrayBuffer is not. It is copied once, at call time, and the checks and the encoding use the copy.
  var viewOf = function(v) {
    try { return [taBuffer(v), taOffset(v), taLen(v)]; } catch (x) { /* not a typed array */ }
    try { return [dvBuffer(v), dvOffset(v), dvLen(v)]; } catch (x) { /* not a DataView */ }
    return null;
  };
  var isShared = function(b) {
    if (sabLen === null) return false;
    try { sabLen(b); return true; } catch (x) { return false; }
  };
  var isBufferSource = function(x) {
    if (typeof x !== 'object' || x === null) return false;
    if (isView(x)) {
      var v = viewOf(x);
      return v !== null && !isShared(v[0]);
    }
    try { bufLen(x); return true; } catch (x2) { return false; }
  };
  var bytes = function(x) {
    if (!isBufferSource(x)) shape();
    if (isView(x)) {
      var v = viewOf(x);
      return new Bytes(new Bytes(v[0], v[1], v[2]));
    }
    return new Bytes(new Bytes(x, 0, bufLen(x)));
  };

  var wellFormed = String.prototype.toWellFormed ? uncurry(String.prototype.toWellFormed) : function(s) {
    var out = '';
    for (var i = 0; i < s.length; i++) {
      var c = codeAt(s, i);
      if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length && (codeAt(s, i + 1) & 0xfc00) === 0xdc00) {
        out += s[i] + s[i + 1];
        i++;
      } else if (c >= 0xd800 && c <= 0xdfff) {
        out += '�';
      } else {
        out += s[i];
      }
    }
    return out;
  };
  // Well-formed, then cut to LABEL_MAX code points.
  var cutName = function(s) {
    var text = wellFormed(s), i = 0, count = 0;
    while (i < text.length && count < LABEL_MAX) {
      var c = codeAt(text, i);
      i += c >= 0xd800 && c <= 0xdbff ? 2 : 1;
      count++;
    }
    return slice(text, 0, i);
  };

  // Where a call may run: the top frame of a tuple-origin document whose host the rp names. A rejection's name, or ''.
  var isIp = function(h) {
    if (h[0] === '[') return true;
    for (var i = 0; i < h.length; i++) {
      var c = h[i];
      if (c !== '.' && (c < '0' || c > '9')) return false;
    }
    return h.length > 0;
  };
  // Whether the document has an opaque origin (a CSP sandbox without allow-same-origin): `self.origin` is "null" then, while
  // `location.origin` keeps the URL's. Read once here, before any page script: `window.origin` is replaceable by the page
  // and a document's sandboxing never changes. `loc.origin` still catches a URL with no tuple origin (data:, file:).
  var opaque = win.origin === 'null';
  var scope = function(rpId) {
    if (win.top !== win) return 'NotAllowedError';
    if (opaque || loc.origin === 'null') return 'NotAllowedError';
    var host = loc.hostname;
    if (isIp(host)) return 'SecurityError';
    var rp = rpId === undefined ? host : rpId;
    if (rp === '') return 'SecurityError';
    if (rp !== host && (host.length <= rp.length || slice(host, host.length - rp.length - 1) !== '.' + rp)) {
      return 'SecurityError';
    }
    return '';
  };

  // The one call in flight (`modal`, posted) and the one conditional get the page holds (`cond`, never posted).
  var modal = null, cond = null;
  var settle = function(call, ok, value) {
    if (call.done) return;
    call.done = true;
    if (call.timer !== null) unlater(call.timer);
    if (call.signal !== undefined) removeListener(call.signal, 'abort', call.onAbort);
    if (modal === call) modal = null;
    if (cond === call) cond = null;
    if (ok) call.resolve(value); else call.reject(value);
  };
  // An abort (`name` null: the signal's reason), a timeout or a modal call that starts. A posted call tells the host.
  var end = function(call, name) {
    if (call.done) return;
    if (call.token !== null) send('passkey-end ' + call.token);
    settle(call, false, name === null ? reasonOf(call.signal) : new Exception(MESSAGE, name));
  };
  var open = function(resolve, reject, token, kind, signal) {
    var call = {
      token: token, kind: kind, resolve: resolve, reject: reject, done: false, timer: null, signal: signal,
      onAbort: null
    };
    if (signal !== undefined) {
      call.onAbort = function() { end(call, null); };
      addListener(signal, 'abort', call.onAbort);
    }
    return call;
  };

  // What the page reads back (w1): a built object is a Proxy over an object of the real prototype, known to `built`.
  var built = new Weak();
  var born = function(proto, rec) {
    var o = new Wrap(make(proto), {});
    wmSet(built, o, rec);
    return o;
  };
  var attProto = typeof AuthenticatorAttestationResponse === 'undefined' ? Object.prototype :
    AuthenticatorAttestationResponse.prototype;
  var asrProto = typeof AuthenticatorAssertionResponse === 'undefined' ? Object.prototype :
    AuthenticatorAssertionResponse.prototype;
  var build = function(c, kind) {
    var create = kind === 'create', r = own(c, 'response'), id = own(c, 'id');
    if (b64Len(id) < 1) throw new Err('bad id');
    var resp = {k: create ? 'att' : 'asr', clientDataJSON: dec(own(r, 'clientDataJSON'))};
    resp.authenticatorData = dec(own(r, 'authenticatorData'));
    var rj = {clientDataJSON: own(r, 'clientDataJSON'), authenticatorData: own(r, 'authenticatorData')};
    if (create) {
      resp.attestationObject = dec(own(r, 'attestationObject'));
      resp.publicKey = dec(own(r, 'publicKey'));
      resp.publicKeyAlgorithm = -7;
      rj.attestationObject = own(r, 'attestationObject');
      rj.publicKey = own(r, 'publicKey');
      rj.publicKeyAlgorithm = -7;
      rj.transports = ['internal'];
    } else {
      resp.signature = dec(own(r, 'signature'));
      var uh = own(r, 'userHandle');
      resp.userHandle = uh === undefined || uh === null ? null : dec(uh);
      rj.signature = own(r, 'signature');
      rj.userHandle = uh === undefined ? null : uh;
    }
    var ext = own(c, 'clientExtensionResults');
    var attach = own(c, 'authenticatorAttachment');
    var cred = {
      k: 'cred', id: id, rawId: dec(id), attach: typeof attach === 'string' ? attach : null,
      ext: stringify(isObj(ext) ? ext : {})
    };
    cred.response = born(create ? attProto : asrProto, resp);
    cred.json = stringify({
      id: id, rawId: id, type: 'public-key', authenticatorAttachment: cred.attach,
      clientExtensionResults: parse(cred.ext), response: rj
    });
    return born(PKC.prototype, cred);
  };
  var patch = function(proto, name, fits, answerFrom) {
    if (!proto) return;
    var d = descOf(proto, name);
    if (!d) return;
    if (d.get) {
      var og = d.get;
      define(proto, name, {
        get: function() {
          var rec = wmGet(built, this);
          return rec !== undefined && fits(rec) ? answerFrom(rec) : apply(og, this, []);
        },
        set: d.set, enumerable: d.enumerable, configurable: true
      });
    } else if (typeof d.value === 'function') {
      var om = d.value;
      define(proto, name, {
        value: function() {
          var rec = wmGet(built, this);
          return rec !== undefined && fits(rec) ? answerFrom(rec) : apply(om, this, arguments);
        },
        writable: true, enumerable: d.enumerable, configurable: true
      });
    }
  };
  var isCred = function(r) { return r.k === 'cred'; };
  var isResp = function(r) { return r.k === 'att' || r.k === 'asr'; };
  var isAtt = function(r) { return r.k === 'att'; };
  var isAsr = function(r) { return r.k === 'asr'; };
  var protoNamed = function(ctor) { return ctor ? ctor.prototype : null; };
  var CredP = protoNamed(typeof Credential === 'undefined' ? null : Credential);
  var RespP = protoNamed(typeof AuthenticatorResponse === 'undefined' ? null : AuthenticatorResponse);
  patch(CredP, 'id', isCred, function(r) { return r.id; });
  patch(CredP, 'type', isCred, function() { return 'public-key'; });
  patch(PKC.prototype, 'rawId', isCred, function(r) { return r.rawId; });
  patch(PKC.prototype, 'response', isCred, function(r) { return r.response; });
  patch(PKC.prototype, 'authenticatorAttachment', isCred, function(r) { return r.attach; });
  patch(PKC.prototype, 'getClientExtensionResults', isCred, function(r) { return parse(r.ext); });
  patch(PKC.prototype, 'toJSON', isCred, function(r) { return parse(r.json); });
  patch(RespP, 'clientDataJSON', isResp, function(r) { return r.clientDataJSON; });
  patch(attProto, 'attestationObject', isAtt, function(r) { return r.attestationObject; });
  patch(attProto, 'getTransports', isAtt, function() { return ['internal']; });
  patch(attProto, 'getAuthenticatorData', isAtt, function(r) { return copyBuffer(r.authenticatorData); });
  patch(attProto, 'getPublicKey', isAtt, function(r) { return copyBuffer(r.publicKey); });
  patch(attProto, 'getPublicKeyAlgorithm', isAtt, function(r) { return r.publicKeyAlgorithm; });
  patch(asrProto, 'authenticatorData', isAsr, function(r) { return r.authenticatorData; });
  patch(asrProto, 'signature', isAsr, function(r) { return r.signature; });
  patch(asrProto, 'userHandle', isAsr, function(r) { return r.userHandle; });

  // The page's answer to `token`: the host calls this (bound to our origin) with the app's reply. A token not held is
  // ignored; otherwise the call settles and the host is told the call is over, so one answered here clears its ask.
  var answer = function(token, reply) {
    var call = modal;
    if (call === null || call.token !== token) return;
    var ok = false, out;
    try {
      if (reply === null) {
        out = new Exception(MESSAGE, 'NotAllowedError');
      } else if (hasOwn(reply, 'error')) {
        out = new Exception(MESSAGE, str(reply.error));
      } else if (hasOwn(reply, 'credential')) {
        out = build(reply.credential, call.kind);
        ok = true;
      } else {
        out = new Exception(MESSAGE, 'NotAllowedError');
      }
    } catch (x) {
      out = new Exception(MESSAGE, 'NotAllowedError');
    }
    send('passkey-end ' + token);
    settle(call, ok, out);
  };
  define(win, '__mfPasskeyAnswer', {value: answer, writable: false, enumerable: false, configurable: false});

  // What a call reads from the page: each member once, into a plain copy (`raw`), so the page's getters run once and
  // the engine is never handed an object the page can still be read through.
  var dict = function(v, read) { return isObj(v) ? read(v) : v; };
  var listOf = function(v, cap, item) {
    if (!isArray(v)) return v;
    var n = min(v.length, cap), out = [];
    for (var i = 0; i < n; i++) {
      var e = v[i];
      push(out, isObj(e) ? item(e) : e);
    }
    return out;
  };
  var credOf = function(e) { return {type: e.type, id: e.id}; };
  var rawCreate = function(pk) {
    return {
      challenge: pk.challenge,
      rp: dict(pk.rp, function(r) { return {id: r.id, name: r.name}; }),
      user: dict(pk.user, function(u) { return {id: u.id, name: u.name, displayName: u.displayName}; }),
      pubKeyCredParams: listOf(pk.pubKeyCredParams, PARAMS_MAX, function(e) { return {type: e.type, alg: e.alg}; }),
      timeout: pk.timeout,
      excludeCredentials: listOf(pk.excludeCredentials, LIST_MAX + 1, credOf),
      authenticatorSelection: dict(pk.authenticatorSelection, function(s) {
        return {authenticatorAttachment: s.authenticatorAttachment, userVerification: s.userVerification};
      }),
      extensions: dict(pk.extensions, function(x) { return {credProps: x.credProps}; })
    };
  };
  var rawGet = function(pk) {
    return {
      challenge: pk.challenge, rpId: pk.rpId, timeout: pk.timeout,
      allowCredentials: listOf(pk.allowCredentials, LIST_MAX + 1, credOf), userVerification: pk.userVerification
    };
  };

  // The IDL conversions, over `raw`; a member the engine would refuse as a type error is a SHAPE.
  var reqStr = function(v) {
    if (v === undefined) shape();
    return str(v);
  };
  var optStr = function(v) { return v === undefined ? undefined : str(v); };
  var enforceRange = function(v) {
    if (v === undefined) return undefined;
    var n = toNumber(v);
    if (!finite(n)) shape();
    n = trunc(n);
    if (n < 0 || n > ENFORCE_MAX) shape();
    return n;
  };
  // WebIDL `long`: ToNumber, then the integer part modulo 2^32 as a signed 32-bit value (NaN and infinities are 0).
  var toLong = function(v) {
    var n = toNumber(v);
    if (!finite(n)) return 0;
    n = trunc(n) % TWO32;
    if (n < 0) n += TWO32;
    return n >= TWO32 / 2 ? n - TWO32 : n;
  };
  var descriptors = function(v) {
    if (v === undefined) return [];
    if (!isArray(v)) shape();
    var out = [];
    for (var i = 0; i < v.length; i++) {
      var d = v[i];
      if (!isObj(d)) shape();
      push(out, {type: reqStr(d.type), id: bytes(d.id)});
    }
    return out;
  };
  var convertCreate = function(r) {
    var p = {challenge: bytes(r.challenge)};
    if (!isObj(r.rp) || !isObj(r.user)) shape();
    p.rpName = reqStr(r.rp.name);
    p.rpId = optStr(r.rp.id);
    p.userId = bytes(r.user.id);
    p.userName = reqStr(r.user.name);
    reqStr(r.user.displayName);
    if (!isArray(r.pubKeyCredParams)) shape();
    p.params = [];
    for (var i = 0; i < r.pubKeyCredParams.length; i++) {
      var e = r.pubKeyCredParams[i];
      if (!isObj(e)) shape();
      push(p.params, {type: reqStr(e.type), alg: toLong(e.alg)});
    }
    p.timeout = enforceRange(r.timeout);
    p.exclude = descriptors(r.excludeCredentials);
    var sel = r.authenticatorSelection;
    if (sel !== undefined && !isObj(sel)) shape();
    // These are DOMStrings, not enums: an unrecognised value reads as absent.
    p.attachment = sel === undefined ? undefined : optStr(sel.authenticatorAttachment);
    p.uv = sel === undefined ? undefined : optStr(sel.userVerification);
    var ext = r.extensions;
    if (ext !== undefined && !isObj(ext)) shape();
    p.credProps = ext !== undefined && !!ext.credProps;
    return p;
  };
  var convertGet = function(r) {
    var p = {challenge: bytes(r.challenge), rpId: optStr(r.rpId), timeout: enforceRange(r.timeout)};
    p.allow = descriptors(r.allowCredentials);
    p.uv = optStr(r.userVerification);
    return p;
  };

  var publicKeyIds = function(list) {
    var out = [];
    for (var i = 0; i < list.length; i++) if (list[i].type === 'public-key') push(out, enc(list[i].id));
    return out;
  };
  // Steps 2 to 10 of the rejections, in order: a rejected promise, or null to go on. Fills `p.ids`.
  var check = function(kind, p, mediation, signal) {
    if (signal !== undefined && abortedOf(signal)) return rejected(reasonOf(signal));
    if (kind === 'create' && (taLen(p.userId) < 1 || taLen(p.userId) > USER_ID_MAX)) {
      return rejected(new Err('user.id must be 1 to 64 bytes'));
    }
    var denied = scope(p.rpId);
    if (denied !== '') return fail(denied);
    if (mediation === 'silent' || mediation === 'immediate') return fail('NotAllowedError');
    if (mediation === 'conditional' && kind === 'create') return fail('NotAllowedError');
    if (mediation === 'conditional' ? (cond !== null || modal !== null) : modal !== null) {
      return fail('OperationError');
    }
    if (kind === 'create') {
      var ok = p.params.length === 0;
      for (var i = 0; i < p.params.length; i++) if (p.params[i].type === 'public-key' && p.params[i].alg === -7) ok = true;
      if (!ok) return fail('NotSupportedError');
      if (p.attachment === 'cross-platform') return fail('NotAllowedError');
      p.ids = publicKeyIds(p.exclude);
    } else {
      p.ids = publicKeyIds(p.allow);
      if (p.allow.length > 0 && p.ids.length === 0) return fail('NotAllowedError');
    }
    return null;
  };

  var uvOf = function(v) { return v === 'required' || v === 'discouraged' ? v : 'preferred'; };
  var askJson = function(kind, p) {
    var rp = p.rpId === undefined ? loc.hostname : p.rpId;
    if (kind === 'create') {
      return stringify({
        rp: rp, challenge: enc(p.challenge), uv: uvOf(p.uv),
        op: {create: {user_id: enc(p.userId), name: cutName(p.userName), exclude: p.ids, cred_props: p.credProps}}
      });
    }
    return stringify({rp: rp, challenge: enc(p.challenge), uv: uvOf(p.uv), op: {get: {allow: p.ids}}});
  };
  // A conditional get: held in the page, never posted; ignores `timeout`.
  var hold = function(signal) {
    return new NativePromise(function(resolve, reject) {
      cond = open(resolve, reject, null, 'get', signal);
    });
  };
  var start = function(kind, p, signal) {
    var tail = ' ' + loc.origin + ' ' + askJson(kind, p);
    if (tail.length > POST_MAX) return rejected(new Err('The request is too large.'));
    return new NativePromise(function(resolve, reject) {
      if (cond !== null) end(cond, 'NotAllowedError');
      var token = newToken(), call = open(resolve, reject, token, kind, signal);
      modal = call;
      if (p.timeout !== undefined) {
        call.timer = later(function() { end(call, 'NotAllowedError'); }, min(max(p.timeout, TIMEOUT_MIN), TIMEOUT_MAX));
      }
      if (!send('passkey ' + token + tail)) settle(call, false, new Exception(MESSAGE, 'NotAllowedError'));
    });
  };

  // `create` and `get`: what the wrapper settles itself, and what it hands the engine.
  var viaEngine = function(original, self, raw, mediation) {
    var copy = {publicKey: raw, signal: ABORTED};
    if (mediation !== undefined) copy.mediation = mediation;
    try { return apply(original, self, [copy]); } catch (x) { return rejected(x); }
  };
  var wrap = function(kind, original) {
    return function(options) {
      var self = this, args = arguments;
      try {
        if (!isObj(options) || !isProto(Container.prototype, self)) return apply(original, self, args);
        var pk = options.publicKey, mediation = options.mediation, signal = options.signal;
        if (pk === undefined) {
          var plain = {}, password = options.password, federated = options.federated, identity = options.identity;
          if (password !== undefined) plain.password = password;
          if (federated !== undefined) plain.federated = federated;
          if (identity !== undefined) plain.identity = identity;
          if (mediation !== undefined) plain.mediation = mediation;
          if (signal !== undefined) plain.signal = signal;
          return apply(original, self, [plain]);
        }
        if (!isObj(pk)) return viaEngine(original, self, pk, mediation);
        var raw = kind === 'create' ? rawCreate(pk) : rawGet(pk), p = null, mode = 'optional';
        try {
          p = kind === 'create' ? convertCreate(raw) : convertGet(raw);
          if (mediation !== undefined) {
            mode = str(mediation);
            if (indexOfList(MEDIATIONS, mode) < 0) shape();
          }
          if (signal !== undefined && !isSignal(signal)) throw new Err(SIGNAL_MESSAGE);
        } catch (x) {
          return x === SHAPE ? viaEngine(original, self, raw, mediation) : rejected(x);
        }
        var refused = check(kind, p, mode, signal);
        if (refused !== null) return refused;
        if (mode === 'conditional') return hold(signal);
        return start(kind, p, signal);
      } catch (x) {
        return rejected(x);
      }
    };
  };
  var indexOfList = function(list, v) {
    for (var i = 0; i < list.length; i++) if (list[i] === v) return i;
    return -1;
  };
  var isSignal = function(s) {
    try { abortedOf(s); return true; } catch (x) { return false; }
  };

  // The signals: each posts one line and resolves `undefined`.
  var signalCall = function(kind, options) {
    try {
      if (!isObj(options)) throw new Err('A dictionary is required.');
      var rpId = options.rpId, data;
      if (typeof rpId !== 'string') throw new Err('rpId is required.');
      if (kind === 'unknown') {
        var cid = options.credentialId;
        if (b64Len(cid) < 1 || b64Len(cid) > ID_MAX) throw new Err('credentialId is not a valid id.');
        data = {unknown: {rp: rpId, id: cid}};
      } else {
        var uid = options.userId;
        if (b64Len(uid) < 1 || b64Len(uid) > USER_ID_MAX) throw new Err('userId is not a valid id.');
        if (kind === 'accepted') {
          var ids = options.allAcceptedCredentialIds;
          if (!isArray(ids)) throw new Err('allAcceptedCredentialIds is required.');
          var list = [];
          for (var i = 0; i < ids.length; i++) {
            var one = ids[i];
            if (b64Len(one) < 1 || b64Len(one) > ID_MAX) throw new Err('An accepted id is not valid.');
            if (i < LIST_MAX) push(list, one);
          }
          data = ids.length > LIST_MAX ? null : {accepted: {rp: rpId, user_id: uid, ids: list}};
        } else {
          var name = options.name, display = options.displayName;
          if (typeof name !== 'string' || typeof display !== 'string') throw new Err('name and displayName are required.');
          data = {details: {rp: rpId, user_id: uid, name: cutName(name)}};
        }
      }
      var denied = scope(rpId);
      if (denied !== '') return fail(denied);
      if (data === null) return resolved(undefined);
      var tail = ' ' + loc.origin + ' ' + stringify(data);
      if (tail.length > POST_MAX) throw new Err('The request is too large.');
      send('passkey-signal' + tail);
      return resolved(undefined);
    } catch (x) {
      return rejected(x);
    }
  };

  var setMember = function(target, name, fn) {
    define(target, name, {value: fn, writable: true, enumerable: true, configurable: true});
  };
  var cd = descOf(Container.prototype, 'create'), gd = descOf(Container.prototype, 'get');
  if (cd && typeof cd.value === 'function') setMember(Container.prototype, 'create', wrap('create', cd.value));
  if (gd && typeof gd.value === 'function') setMember(Container.prototype, 'get', wrap('get', gd.value));
  setMember(PKC, 'isConditionalMediationAvailable', function() { return resolved(false); });
  setMember(PKC, 'isUserVerifyingPlatformAuthenticatorAvailable', function() { return resolved(true); });
  setMember(PKC, 'getClientCapabilities', function() {
    return resolved({
      passkeyPlatformAuthenticator: true, userVerifyingPlatformAuthenticator: true, 'extension:credProps': true,
      signalAllAcceptedCredentials: true, signalCurrentUserDetails: true, signalUnknownCredential: true
    });
  });
  setMember(PKC, 'signalUnknownCredential', function(options) { return signalCall('unknown', options); });
  setMember(PKC, 'signalAllAcceptedCredentials', function(options) { return signalCall('accepted', options); });
  setMember(PKC, 'signalCurrentUserDetails', function(options) { return signalCall('details', options); });
}
