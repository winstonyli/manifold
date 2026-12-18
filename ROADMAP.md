# Roadmap

Ordered milestones, each a question the release answers. Tagging moves the line to `CHANGELOG.md`. Deferred work is in `PARKED.md`.

- v0.14 **The page asks the app** - on WebView2 and CEF, a page's file, permission and HTTP sign-in requests reach the app as asks on the tab's card, with permission grants kept on the jar.
    - Done when: the `asks` stage has one page per kind and passes on both engines. Phase 3 (Part B) of `docs/superpowers/specs/2026-12-04-page-asks-files-permissions-signin-design.md`; plan `docs/superpowers/plans/2026-12-17-page-asks-phase3.md`. Phases 1 and 2 shipped in v0.13.0; their leftovers are in `PARKED.md` "Page asks" and "Storage at pull".
