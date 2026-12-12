// b1 size measurement (storage-carry-followups spec, section 5). Paste into a signed-in tab's console; it prints
// each IndexedDB database's tagged-JSON size, record count and read time, never a value. Stops a database at 64 MiB.
(async () => {
  const STOP = 64 * 1024 * 1024;
  const tag = v => {
    if (v === null || typeof v === 'string' || typeof v === 'boolean') return v;
    if (typeof v === 'number') return Number.isFinite(v) && !Object.is(v, -0) ? v : { $n: String(v) };
    if (typeof v === 'bigint') return { $big: String(v) };
    if (v === undefined) return { $u: 1 };
    if (v instanceof Date) return { $date: v.getTime() };
    if (typeof CryptoKey !== 'undefined' && v instanceof CryptoKey) throw 'cryptokey';
    // Binary values are sized as their base64 length, without reading them.
    if (v instanceof Blob) return { $blob: 'x'.repeat(Math.ceil(v.size * 4 / 3)), type: v.type };
    if (v instanceof ArrayBuffer) return { $ab: 'x'.repeat(Math.ceil(v.byteLength * 4 / 3)) };
    if (ArrayBuffer.isView(v)) return { $view: v.constructor.name, b: 'x'.repeat(Math.ceil(v.byteLength * 4 / 3)) };
    if (v instanceof Map) return { $map: [...v].map(([k, x]) => [tag(k), tag(x)]) };
    if (v instanceof Set) return { $set: [...v].map(tag) };
    if (Array.isArray(v)) return v.map(tag);
    const o = {};
    for (const k of Object.keys(v)) o[k] = tag(v[k]);
    return o;
  };
  const req = q => new Promise((res, rej) => { q.onsuccess = () => res(q.result); q.onerror = () => rej(q.error); });
  const out = { origin: location.origin, dbs: [] };
  const t0 = performance.now();
  for (const { name, version } of await indexedDB.databases()) {
    const t = performance.now();
    let bytes = 0, records = 0, note = '';
    const db = await req(indexedDB.open(name));
    try {
      for (const s of db.objectStoreNames) {
        await new Promise((res, rej) => {
          const c = db.transaction(s).objectStore(s).openCursor();
          c.onerror = () => rej(c.error);
          c.onsuccess = () => {
            const cur = c.result;
            if (!cur) return res();
            try { bytes += JSON.stringify([tag(cur.primaryKey), tag(cur.value)]).length; records++; }
            catch (e) { note = String(e); return res(); }
            if (bytes > STOP) { note = 'over 64 MiB, stopped'; return res(); }
            cur.continue();
          };
        });
        if (note) break;
      }
    } finally { db.close(); }
    out.dbs.push({ db: name, version, stores: db.objectStoreNames.length, records, kib: Math.round(bytes / 1024),
      ms: Math.round(performance.now() - t), note });
  }
  out.total_ms = Math.round(performance.now() - t0);
  out.total_kib = out.dbs.reduce((a, d) => a + d.kib, 0);
  console.log(JSON.stringify(out, null, 1));
  return out;
})();
