# Changelog

## Unreleased

- Ship `init.lua` and `bridge.lua` as release assets and download them from the
  release in `install.sh` (with a repository-source fallback) when there is no
  local checkout.

## v0.3.1

- Fix `install.sh` when run through `curl ... | bash`: guard `BASH_SOURCE[0]`
  under `set -u` and download `lua/init.lua` and `lua/bridge.lua` when there is
  no local checkout beside the script.

## v0.3.0

- Inline status lines (form validation errors, settings errors, ssh group input
  errors, test results) keep one blank row above and below, and every dialog
  keeps exactly one blank row between its content and the button row.
- Input boxes keep the tail of long values visible behind a leading ellipsis
  (`…`) instead of cutting the end, and a focused non-empty field shows a
  trailing `×` clear glyph that empties the field on click.
- Modal key hints share one line in the bottom-left corner of the dialog, with
  buttons always right-aligned (wrapped rows included) so the hint never has to
  wrap or push the dialog taller.
- Every dialog keeps one blank row between its content and the bottom button row.
- New `show_key_hints` setting (Behavior section, default on) toggles all key
  hints: the main bottom bar, header hover hints and dialog hints. The bottom
  `i` help icon stays visible.
- rex-ssh: the Settings dialog's bottom-left `i` help overlay is removed; the
  Test Connection button now sits between Cancel and Save.
- rex-snippets: the delete confirmation drops the "cannot be undone" line; the
  y/n/Esc hint now lives in the dialog corner.

## v0.2.0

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
- Settings: `Ctrl+R` resets defaults as documented; dropdown options are drawn
  inline under their field instead of overlapping other rows
- About help wraps long lines within the dialog width with hanging indentation
- List rows keep a minimum name column before showing row actions (full labels
  only when wide enough, icon actions otherwise)
- English delete confirmation uses English punctuation; tags accept commas and
  semicolons with a visible form hint and docs
- Insert/run errors explain that Rex server 1.1.0-preview (API rev 69)+ is
  required for the terminal `input` method, and READMEs declare the requirement

## v0.1.0

- Snippet manager plugin for Rex with a floating overlay panel, search, create/edit/delete, insert and run
- Mouse and keyboard interaction modeled after rex-ssh (hit regions, hover actions, scroll wheel, modals, toasts)
- Settings modal with overlay ratio, language and delete confirmation; persisted to `settings.json`
- Search field uses the same `[ ... ]` shape as rex-ssh and blinks the cursor in text fields
- Close panel through the bridge (`close_panel`) for immediate panel removal; panic/signal terminal restore
- Row actions appear when a row is selected or hovered, with full labels on wide layouts and icons on narrow ones
- Inline form height adapts to content; detail pane aligned to label/value style with separator
- Removed grouping feature; panel is always a floating overlay (no sidecar layout)
