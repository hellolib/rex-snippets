# Changelog

## Unreleased

- Sidecar / overlay panel layouts matching rex-ssh: `panel_layout`, `panel_ratio`,
  header Layout button and `l` shortcut, settings layout row with conditional ratio
  field, bridge `switch_layout` rebuilds the panel as a split or a floating layer
- Empty-state text matches rex-ssh: `还没有 Snippet。` / `未选择 Snippet`
- macOS support: default shortcut `cmd+option+i`, bundled `Rex Server.app` CLI
  fallback, `$TMPDIR`-based runtime dir with short hashed socket paths,
  blocking accepted sockets (BSD `O_NONBLOCK` inheritance), release-binary
  downloads via `install.sh` with `SHA256SUMS` verification

- Windows support: platform abstraction layer with Unix socket / named pipe IPC,
  flock / LockFileEx data locking, atomic write via MoveFileExW, and
  SetConsoleCtrlHandler shutdown handling
- `init` now embeds the Lua plugin in the binary and writes both the plugin
  files and the managed `require("rex-snippets").setup{}` block without needing
  python3
- Added `install.ps1`, a release workflow with Linux/macOS/Windows assets and
  SHA256SUMS, plus Windows paths for code, data and binary

## v0.1.0

- Snippet manager plugin for Rex with a floating overlay panel, search, create/edit/delete, insert and run
- Mouse and keyboard interaction modeled after rex-ssh (hit regions, hover actions, scroll wheel, modals, toasts)
- Settings modal with overlay ratio, language and delete confirmation; persisted to `settings.json`
- Search field uses the same `[ ... ]` shape as rex-ssh and blinks the cursor in text fields
- Close panel through the bridge (`close_panel`) for immediate panel removal; panic/signal terminal restore
- Row actions appear when a row is selected or hovered, with full labels on wide layouts and icons on narrow ones
- Inline form height adapts to content; detail pane aligned to label/value style with separator
- Removed grouping feature; panel is always a floating overlay (no sidecar layout)
