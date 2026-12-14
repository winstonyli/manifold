(dbs) => {
    // Everything the callbacks need is captured here, at document creation, before any page script can replace it.
    const idb = indexedDB;
    const apply = Reflect.apply;
    const defineProperty = Object.defineProperty;
    const objectKeys = Object.keys;
    const isArray = Array.isArray;
    const atobFn = atob;
    const Bytes = Uint8Array;
    const DateCtor = Date;
    const MapCtor = Map;
    const SetCtor = Set;
    const BlobCtor = Blob;
    const BigIntFn = BigInt;
    // A null prototype, so only these names resolve; an engine without Float16Array leaves it `undefined`, and a
    // database that uses it fails to decode and is skipped.
    const ctors = {
        __proto__: null,
        Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array,
        Float16Array: globalThis.Float16Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array, DataView,
    };
    const deleteDatabase = idb.deleteDatabase;
    const openDatabase = idb.open;
    const createObjectStore = IDBDatabase.prototype.createObjectStore;
    const closeDatabase = IDBDatabase.prototype.close;
    const createIndex = IDBObjectStore.prototype.createIndex;
    const putRecord = IDBObjectStore.prototype.put;
    const abortTransaction = IDBTransaction.prototype.abort;
    const preventDefault = Event.prototype.preventDefault;
    const stopPropagation = Event.prototype.stopPropagation;

    const put = (o, k, v) => defineProperty(o, k, { value: v, enumerable: true, writable: true, configurable: true });
    const bytesOf = (text) => {
        const bin = atobFn(text);
        const out = new Bytes(bin.length);
        for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
        return out;
    };
    const object = (v) => {
        const out = {};
        for (const k of objectKeys(v)) put(out, k, decode(v[k]));
        return out;
    };
    // The exact inverse of `idb_read.js`'s tagging.
    const decode = (v) => {
        if (typeof v !== "object" || v === null) return v;
        if (isArray(v)) {
            const out = [];
            for (let i = 0; i < v.length; i++) out.push(decode(v[i]));
            return out;
        }
        const first = objectKeys(v)[0];
        switch (first) {
            case "$date": return new DateCtor(v.$date === null ? NaN : v.$date);
            case "$ab": return bytesOf(v.$ab).buffer;
            case "$view": {
                const Ctor = ctors[v.$view];
                if (!Ctor) throw new Error("view");
                return new Ctor(bytesOf(v.b).buffer);
            }
            case "$blob": return new BlobCtor([bytesOf(v.$blob)], { type: v.type });
            case "$map": return new MapCtor(v.$map.map((e) => [decode(e[0]), decode(e[1])]));
            case "$set": return new SetCtor(v.$set.map(decode));
            case "$big": return BigIntFn(v.$big);
            case "$n": return v.$n === "NaN" ? NaN : v.$n === "Infinity" ? Infinity : v.$n === "-Infinity" ? -Infinity : -0;
            case "$u": return undefined;
            case "$obj": return object(v.$obj);
            default: return object(v);
        }
    };

    // Decode every record now, synchronously: the callbacks below only create and put ready values.
    const ready = [];
    for (const d of dbs) {
        try {
            const stores = [];
            for (const s of d.stores) {
                const records = [];
                for (const r of s.records) {
                    records.push([decode(r[0]), decode(r[1])]);
                }
                stores.push({ name: s.name, keyPath: s.keyPath, autoIncrement: s.autoIncrement, indexes: s.indexes, records });
            }
            ready.push({ name: d.name, version: d.version, stores });
        } catch (x) {}
    }

    const quiet = (request) => {
        request.onerror = (e) => {
            apply(preventDefault, e, []);
            apply(stopPropagation, e, []);
        };
    };
    // Each database: delete, then open in the same task without waiting for the delete, which puts this open ahead of
    // the site's own.
    for (const d of ready) {
        try {
            quiet(apply(deleteDatabase, idb, [d.name]));
            const request = apply(openDatabase, idb, [d.name, d.version]);
            quiet(request);
            request.onupgradeneeded = () => {
                const db = request.result;
                db.onversionchange = () => apply(closeDatabase, db, []);
                try {
                    for (let i = 0; i < d.stores.length; i++) {
                        const s = d.stores[i];
                        const options = s.keyPath === null ? { autoIncrement: s.autoIncrement } : { keyPath: s.keyPath, autoIncrement: s.autoIncrement };
                        const store = apply(createObjectStore, db, [s.name, options]);
                        for (let j = 0; j < s.indexes.length; j++) {
                            const ix = s.indexes[j];
                            apply(createIndex, store, [ix.name, ix.keyPath, { unique: ix.unique, multiEntry: ix.multiEntry }]);
                        }
                        for (let j = 0; j < s.records.length; j++) {
                            const r = s.records[j];
                            try { quiet(apply(putRecord, store, s.keyPath === null ? [r[1], r[0]] : [r[1]])); } catch (x) {}
                        }
                    }
                } catch (x) {
                    try { apply(abortTransaction, request.transaction, []); } catch (y) {}
                }
            };
            request.onsuccess = () => apply(closeDatabase, request.result, []);
        } catch (x) {}
    }
}
