() => {
    if ((location.protocol !== "http:" && location.protocol !== "https:") || location.origin === "null") return null;
    const entries = (area) => {
        const list = [];
        for (let i = 0; i < area.length; i++) {
            const key = area.key(i);
            list.push([key, area.getItem(key)]);
        }
        return list;
    };
    return JSON.stringify({ origin: location.origin, local: entries(localStorage), session: entries(sessionStorage) });
}
