# Changelog

## v0.1.0

- Snippet manager plugin for Rex with a floating overlay panel, search, create/edit/delete, insert and run
- Mouse and keyboard interaction modeled after rex-ssh (hit regions, hover actions, scroll wheel, modals, toasts)
- Settings modal with overlay ratio, language and delete confirmation; persisted to `settings.json`
- Search field uses the same `[ ... ]` shape as rex-ssh and blinks the cursor in text fields
- Close panel through the bridge (`close_panel`) for immediate panel removal; panic/signal terminal restore
- Row actions appear when a row is selected or hovered, with full labels on wide layouts and icons on narrow ones
- Inline form height adapts to content; detail pane aligned to label/value style with separator
- Removed grouping feature; panel is always a floating overlay (no sidecar layout)
