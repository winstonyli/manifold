# Roadmap

Ordered milestones, each a question the release answers. Tagging moves the line to `CHANGELOG.md`. Deferred work is in `PARKED.md`, with the long-term direction (its "Live canvas") first.

- v0.16 **Working split view** - Any pane can be split again, holds any open or new tab, and takes mouse, wheel and keyboard, on WebView2 and CEF.
  - Done when: a gate stage builds a nested three-pane layout, types into, clicks and scrolls each pane on both engines with the other panes getting none of it, drags a divider, closes a pane, and finds the layout again after a restart.
