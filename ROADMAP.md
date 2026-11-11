# Roadmap

Ordered milestones, each a question the release answers. Tagging moves the line to `CHANGELOG.md`. Deferred work is in `PARKED.md`.

- v0.12 **Web tabs feel native** - typing, pointer and page dialogs in a web tab behave as they do in Edge.
    - Done when: key to screen is within one display frame of Edge on the same page (`scripts/keylat.ps1`), and the pointer cursor, `alert`/`confirm`/`prompt` and `<select>` work on WebView2 and CEF. The gaps are listed in `PARKED.md` "Native feel (2026-11-08)".
