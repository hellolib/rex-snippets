<p align="center">
  <img src="assets/logo/rex-snippets-wordmark.png" alt="rex-snippets" width="560">
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README-zh.md">中文</a>
</p>

Snippet manager plugin for [Rex](https://superlogical.com/rex/). It adds a
panel (sidecar or overlay, same layout model as rex-ssh) for saving reusable
commands, with search, create / edit / delete, insert into the focused terminal
and run immediately.
Built with a Lua plugin entry, a small Rust bridge and a ratatui TUI.

## Features

- Sidecar or overlay panel (`cmd+option+i` on macOS, `ctrl+alt+i` on Linux to toggle); switch with the header Layout button or `l`; sidecar docks beside the terminal, overlay floats centered
- Search across name, tags, command and notes (`/`, `Ctrl+U` clears)
- Create, edit and delete snippets with validation and delete confirmation
- Multi-line command editor in the form (`Enter` inserts a newline)
- Insert the command into the focused terminal without pressing Enter (`Enter`)
  or run it immediately (`Ctrl+R`)
- Row actions on the selected or hovered row: `↵ 插入`, `⏵ 运行`, `✎ 编辑`,
  `× 删除`; double-click a row to insert
- Tags shown after the name as muted `#tag` labels in the list and detail
- Settings: panel layout (sidecar / overlay), sidecar ratio or overlay ratio (0.05–0.90), language, confirm before delete
- About dialog (`?` or the bottom-right `i`): version, GitHub repository link
  and scrollable usage help
- Mouse and keyboard support (click, hover, wheel, `PgUp`/`PgDn`, modals)
- Bilingual UI (`en-US` / `zh-CN`), plain JSON storage at
  `~/.local/share/rex-snippets/snippets.json`

## Requirements

- Rex server with a local endpoint (Unix socket on Linux / macOS, named pipe or
  loopback TCP on Windows)
- **Inserting / running commands requires Rex server 1.1.0-preview (API rev 69)
  or newer**, which provides the terminal `input` method; Rex 1.0.x stable lacks
  it, so insert/run fails there while browsing, searching and editing snippets
  still work
- Rust toolchain when building from source

## Install

From a checkout:

```sh
./install.sh --from-source
```

From GitHub (Linux and macOS download a release binary and verify it against
`SHA256SUMS`):

```sh
curl -fsSL https://github.com/hellolib/rex-snippets/releases/latest/download/install.sh | bash
```

The installer copies the Lua plugin to `~/.config/rex/rex-snippets/`, installs
`~/.local/bin/rex-snippets`, creates the data directory, adds a managed
`require("rex-snippets").setup{}` block to `~/.config/rex/init.lua`, and reloads
the Rex config. `rex-snippets init` (also run by the installer) embeds the Lua
plugin in the binary and writes both the plugin files and the marker block.

macOS: install the same way as above. Releases ship `rex-snippets-macos-aarch64`
and `rex-snippets-macos-x86_64` binaries; `./install.sh --from-source` builds
with a local Rust toolchain instead. If `rex` is not on `PATH`, the installer and
the plugin fall back to the CLI bundled in `Rex Server.app`, and the default
shortcut is `cmd+option+i`.

On Windows use PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
# or from a release:
irm https://github.com/hellolib/rex-snippets/releases/latest/download/install.ps1 | iex
```

`install.ps1` downloads `rex-snippets-windows-x86_64.exe` (or installs
`REX_SNIPPETS_BIN_SRC`), verifies `SHA256SUMS`, and installs to
`%LOCALAPPDATA%\Programs\rex-snippets\rex-snippets.exe`. Code lives in
`%APPDATA%\rex\rex-snippets`, data in `%LOCALAPPDATA%\rex-snippets`.

## Configuration

Default shortcut is `cmd+option+i` on macOS and `ctrl+alt+i` on Linux. Overrides in
`~/.config/rex/init.lua`:

```lua
require("rex-snippets").setup{
  key = "cmd+option+i",      -- macOS: cmd+option+i, Linux: ctrl+alt+i (false to disable)
  panel_layout = "overlay",  -- "sidecar" | "overlay" (default overlay)
  panel_ratio = 0.30,        -- sidecar width ratio (panel_layout = "sidecar")
  overlay_ratio = 0.70,      -- overlay width/height share of the window
  language = "auto",      -- "auto", "zh-CN", or "en-US"
}
```

Settings changed in the panel are written to
`~/.local/share/rex-snippets/settings.json` and override `setup{}`
(priority: defaults < `setup{}` < `settings.json`).

Environment overrides: `REX_CONFIG`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`,
`REX_SNIPPETS_CODE_DIR`, `REX_SNIPPETS_DATA_DIR`, `REX_SNIPPETS_INIT_LUA`,
`REX_SNIPPETS_BIN`, `REX_SNIPPETS_LANG`.

Icons: the panel uses text-only Unicode symbols (`↵`, `⏵`, `✎`, `×`, `⌕`,
`⚙`, `i`, `+`) and never requires a Nerd Font or color emoji font.

## Usage

Open the panel with `ctrl+alt+i` (Linux) / `cmd+option+i` (macOS) or the
`rex_snippets_open` action. Header
buttons: New (`+`), Layout, Settings and Search; buttons show labels on wide panels and
collapse to icons on narrow panels. The About button at the bottom-right uses a
simple `i` symbol and shows the version, repository link and scrollable help.

| Key | Action |
| --- | --- |
| `j`/`k`/arrows, `PgUp`/`PgDn` | Move selection |
| `Enter` | Insert the command into the focused terminal (no Enter) |
| `Ctrl+R` | Insert and press Enter |
| `/` | Search (`Ctrl+U` clears, `Esc` clears and closes) |
| `n` | New snippet |
| `e` | Edit the selected snippet |
| `d` | Delete the selected snippet |
| `s` | Settings |
| `?` | About / help |
| `q` / `Esc` | Close the panel |

Form fields: `名称` (optional), `命令` (required, multi-line rounded box where
`Enter` inserts a newline), `标签`, `备注` (placed last). Separate tags with a
comma or semicolon (`,` / `;`, full-width forms also work). `Tab`/`↑↓` moves
between fields, `Ctrl+S` saves, `Esc` cancels, and the bottom row holds
`取消` / `保存`.

Detail pane: title (name), separator, then label-aligned fields `标签`,
`更新`, `命令`, `备注`.

Version: `rex-snippets version`, `-V` or `--version` prints
`rex-snippets <version>`.

## Files

- `~/.config/rex/rex-snippets/`: Lua plugin entry (`init.lua`, `bridge.lua`);
  `%APPDATA%\rex\rex-snippets` on Windows
- `~/.local/bin/rex-snippets`: panel and bridge binary;
  `%LOCALAPPDATA%\Programs\rex-snippets\rex-snippets.exe` on Windows
- `~/.local/share/rex-snippets/snippets.json`: snippet records;
  `%LOCALAPPDATA%\rex-snippets` on Windows
- `~/.local/share/rex-snippets/settings.json`: panel settings
- `assets/logo/`: logo assets (app icon, mascot, wordmark, banners)

## Development

```sh
cargo check --offline
cargo test --offline
cargo build --release --offline
```

## Uninstall

```sh
./uninstall.sh           # keep data directory
./uninstall.sh --purge   # also remove data directory
```

## License

MIT
