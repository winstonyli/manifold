# Roadmap

Ordered milestones, each a question the release answers. Tagging moves the line to `CHANGELOG.md`. Deferred work is in `PARKED.md`.

- v0.13 **Jars carry a sign-in** - a jar's tabs share one engine profile per engine whose site data survives a restart, and its cookies and top-frame storage follow a tab across an engine swap and a sleep.
    - Done when: the pre-tag full gate with `WITH_ENGINES=cef` passes on the bump commit (`jar`, `jar-cef` with `swapls`). Phases 1 and 2 of `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md` built it; their leftovers are in `PARKED.md` "Page asks" and "Storage at pull".
- v0.14 **The page asks the app** - on WebView2 and CEF, a page's file, permission and HTTP sign-in requests reach the app as asks on the tab's card, with permission grants kept on the jar.
    - Done when: the `asks` stage has one page per kind and passes on both engines. Phase 3 (Part B) of the same spec; no plan yet.
