async (budget, total, grace) => {
    if ((location.protocol !== "http:" && location.protocol !== "https:") || location.origin === "null") return null;
    const put = (o, k, v) => Object.defineProperty(o, k, { value: v, enumerable: true, writable: true, configurable: true });
    const toString = (v) => Object.prototype.toString.call(v).slice(8, -1);
    const views = ["Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array",
        "Float16Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array", "DataView"];
    // Base64 of bytes: the binary string is built in 32 KiB slices, joined, and encoded once.
    const b64 = (bytes) => {
        const parts = [];
        for (let i = 0; i < bytes.length; i += 32768) parts.push(String.fromCharCode.apply(null, bytes.subarray(i, i + 32768)));
        return btoa(parts.join(""));
    };
    // The length `JSON.stringify` will write for a string: 6 characters for a lone surrogate or a control character
    // without a short escape, 2 for `\b \t \n \f \r`, a quote or a backslash.
    const sz = (s) => s.length
        + 5 * (s.match(/[\u0000-\u0007\u000b\u000e-\u001f]|[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g) || []).length
        + (s.match(/["\\\b\t\n\f\r]/g) || []).length;
    const unknown = () => { throw new Error("unknown"); };
    // Tags one value synchronously, adding to `c.size` an estimate of the final text. Binary is not encoded here: a job
    // fills its placeholder once its database is known to be carried.
    const tag = (v, c, stack) => {
        const add = (n) => { c.size += n; if (c.size > budget) throw new Error("over budget"); };
        const adds = (s, n = 0) => { if (c.size + n + s.length > budget) throw new Error("over budget"); add(n + sz(s)); };
        switch (typeof v) {
            case "string": adds(v); return v;
            case "boolean": add(8); return v;
            case "undefined": add(8); return { $u: 1 };
            case "bigint": add(8 + String(v).length); return { $big: String(v) };
            case "number":
                if (Number.isFinite(v) && !Object.is(v, -0)) { add(8); return v; }
                add(16);
                return { $n: Object.is(v, -0) ? "-0" : String(v) };
            case "object": break;
            default: return unknown();
        }
        if (v === null) { add(8); return null; }
        if (stack.includes(v)) return unknown();
        stack.push(v);
        try {
            const kind = toString(v);
            if (Array.isArray(v)) {
                for (const k of Object.keys(v)) if (String(k >>> 0) !== k || +k >= v.length) return unknown();
                if (Object.keys(v).length !== v.length) return unknown();
                add(8);
                const out = [];
                for (let i = 0; i < v.length; i++) out.push(tag(v[i], c, stack));
                return out;
            }
            if (kind === "Date") { add(16); return { $date: Number.isNaN(v.getTime()) ? null : v.getTime() }; }
            if (kind === "ArrayBuffer") {
                add(16 + Math.ceil(v.byteLength * 4 / 3));
                const o = { $ab: null };
                c.jobs.push({ o, k: "$ab", bytes: new Uint8Array(v) });
                return o;
            }
            if (views.includes(kind)) {
                add(24 + Math.ceil(v.byteLength * 4 / 3));
                const o = { $view: kind, b: null };
                c.jobs.push({ o, k: "b", bytes: new Uint8Array(v.buffer, v.byteOffset, v.byteLength) });
                return o;
            }
            if (kind === "Blob") {
                add(24 + v.type.length + Math.ceil(v.size * 4 / 3));
                const o = { $blob: null, type: v.type };
                c.jobs.push({ o, k: "$blob", blob: v });
                return o;
            }
            if (kind === "Map") {
                add(16);
                const out = [];
                for (const [k, x] of v) out.push([tag(k, c, stack), tag(x, c, stack)]);
                return { $map: out };
            }
            if (kind === "Set") {
                add(16);
                const out = [];
                for (const x of v) out.push(tag(x, c, stack));
                return { $set: out };
            }
            if (kind !== "Object") return unknown();
            add(8);
            const keys = Object.keys(v);
            const inner = {};
            let wrap = false;
            for (const k of keys) {
                if (k === "__proto__" || k.startsWith("$")) wrap = true;
                adds(k, 8);
                put(inner, k, tag(v[k], c, stack));
            }
            return wrap ? { $obj: inner } : inner;
        } finally {
            stack.pop();
        }
    };

    let closed = false;
    let timerId = 0;
    const timer = new Promise((resolve) => { timerId = setTimeout(resolve, total); });
    const left = [];
    const states = [];
    const finished = [];
    let listed = false;

    // One database, read in one readonly transaction. A promise of its tagged stores.
    const readStores = (db, c) => new Promise((resolve, reject) => {
        const names = Array.from(db.objectStoreNames);
        const tx = db.transaction(names, "readonly");
        c.tx = tx;
        const stores = [];
        let failed = false;
        const fail = (e) => {
            if (failed) return;
            failed = true;
            try { tx.abort(); } catch (x) {}
            reject(e);
        };
        tx.oncomplete = () => resolve(stores);
        tx.onabort = () => fail(tx.error || new Error("aborted"));
        for (const name of names) {
            const os = tx.objectStore(name);
            const keyPath = Array.isArray(os.keyPath) ? Array.from(os.keyPath) : os.keyPath;
            const indexes = [];
            for (const iname of Array.from(os.indexNames)) {
                const ix = os.index(iname);
                const ikp = Array.isArray(ix.keyPath) ? Array.from(ix.keyPath) : ix.keyPath;
                indexes.push({ name: iname, keyPath: ikp, unique: ix.unique, multiEntry: ix.multiEntry });
                c.size += 32 + sz(iname) + JSON.stringify(ikp).length;
            }
            const entry = { name, keyPath, autoIncrement: os.autoIncrement, indexes, records: [] };
            c.size += 48 + sz(name) + JSON.stringify(keyPath).length;
            stores.push(entry);
            const req = os.openCursor();
            req.onsuccess = () => {
                const cursor = req.result;
                if (!cursor) return;
                try {
                    entry.records.push([tag(cursor.key, c, []), tag(cursor.value, c, [])]);
                } catch (e) {
                    fail(e);
                    return;
                }
                cursor.continue();
            };
            req.onerror = () => fail(req.error);
        }
    });

    // Opens `name` without creating it: a database deleted since `databases()` resolves `null`.
    const open = (name) => new Promise((resolve, reject) => {
        const req = indexedDB.open(name);
        let gone = false;
        req.onupgradeneeded = (e) => {
            if (e.oldVersion === 0) {
                gone = true;
                req.transaction.abort();
            }
        };
        req.onsuccess = () => {
            const db = req.result;
            db.onversionchange = () => db.close();
            resolve(db);
        };
        req.onerror = (e) => {
            e.preventDefault();
            if (gone) resolve(null); else reject(req.error);
        };
    });

    const readOne = async (name) => {
        const st = { name, done: false };
        states.push(st);
        let db = null;
        try {
            db = await open(name);
            if (!db || closed) return;
            const c = { size: sz(name) + 32, jobs: [] };
            st.db = db;
            st.c = c;
            const stores = db.objectStoreNames.length === 0 ? [] : await readStores(db, c);
            if (!closed) finished.push({ name, version: db.version, stores, size: c.size, jobs: c.jobs });
        } catch (e) {
            if (!closed) left.push(name.toWellFormed());
        } finally {
            if (db) db.close();
            st.done = true;
        }
    };

    const listing = (async () => {
        try {
            const infos = await indexedDB.databases();
            listed = true;
            await Promise.all(infos.map((info) => readOne(info.name)));
        } catch (e) {}
    })();
    await Promise.race([listing, timer]);
    closed = true;
    // Whatever is still reading stops now: abort its transaction and close its connection, so nothing keeps tagging.
    for (const st of states) {
        if (st.done) continue;
        left.push(st.name.toWellFormed());
        try { if (st.c && st.c.tx) st.c.tx.abort(); } catch (e) {}
        try { if (st.db) st.db.close(); } catch (e) {}
    }
    clearTimeout(timerId);

    // Smallest first, whole databases; the first that does not fit stops it.
    finished.sort((a, b) => a.size - b.size);
    const carry = [];
    let sum = 0;
    let stopped = false;
    for (const d of finished) {
        if (!stopped && sum + d.size <= budget) { sum += d.size; carry.push(d); } else { stopped = true; left.push(d.name.toWellFormed()); }
    }

    // Encode only what is carried: bytes now, Blobs once read.
    const encode = (d) => {
        const waits = [];
        for (const j of d.jobs) {
            if (j.blob) waits.push(j.blob.arrayBuffer().then((buf) => { j.o[j.k] = b64(new Uint8Array(buf)); }));
            else j.o[j.k] = b64(j.bytes);
        }
        if (waits.length === 0) { d.ready = true; return Promise.resolve(); }
        return Promise.all(waits).then(() => { d.ready = true; }).catch(() => {});
    };
    // Encoding has its own grace, past the read's deadline.
    let graceId = 0;
    const graceTimer = new Promise((resolve) => { graceId = setTimeout(resolve, grace); });
    await Promise.race([Promise.all(carry.map(encode)), graceTimer]);
    clearTimeout(graceId);
    const dbs = [];
    for (const d of carry) {
        if (d.ready) dbs.push({ name: d.name, version: d.version, stores: d.stores });
        else left.push(d.name.toWellFormed());
    }
    const value = { dbs, left };
    if (!listed) value.unread = true;
    return JSON.stringify(value);
}
