<p align="center">
  <a href="README.md">English</a> | <a href="README-zh.md">中文</a>
</p>

# rex-snippets

Snippet manager plugin for [Rex](https://superlogical.com/rex/).

A persistent floating overlay panel to store, search, insert and run reusable
commands. Built with a Lua plugin entry, a small Rust bridge and a ratatui TUI.

## Features

- Floating overlay panel (`ctrl+alt+i` to toggle)
- Search across name / tags / command / notes
- Create, edit, delete snippets with confirmation
- Insert into the focused terminal without pressing Enter, or run immediately
- Hover or select a row to reveal actions (insert / run / edit / delete)
- Settings: overlay ratio, language, delete confirmation
- Mouse and keyboard support, matching the rex-ssh panel interaction model
- Plain JSON storage at `~/.local/share/rex-snippets/snippets.json`

## Requirements

- Rex server with a local Unix socket endpoint (Linux / macOS)
- Rust toolchain when building from source

## Install

```sh
./install.sh --from-source
```

The installer copies the Lua plugin to `~/.config/rex/rex-snippets/`, installs
`~/.local/bin/rex-snippets`, creates the data directory, adds a managed
`require("rex-snippets").setup{}` block to `~/.config/rex/init.lua`, and reloads
the Rex config.

## Configuration

```lua
require("rex-snippets").setup{
  key = "ctrl+alt+i",     -- toggle shortcut (false to disable)
  overlay_ratio = 0.70,   -- panel width/height share of the window
  language = "auto",      -- "auto" | "zh-CN" | "en-US"
}
```

Settings changed in the panel are written to
`~/.local/share/rex-snippets/settings.json` and override `setup{}`.

## Usage

| Key | Action |
| --- | --- |
| `j`/`k`/arrows, PgUp/PgDn | Move selection |
| `Enter` | Insert the command into the focused terminal (no Enter) |
| `Ctrl+R` | Insert and press Enter |
| `/` | Search (`Ctrl+U` clear) |
| `n` | New snippet |
| `e` | Edit selected snippet |
| `d` | Delete selected snippet |
| `s` | Settings |
| `?` | Help |
| `q`/`Esc` | Close the panel |

Rows show `↵ ▶ ✎ ×` actions when selected or hovered; click them with the
mouse. Double-click a row to insert it.

## Files

- `~/.config/rex/rex-snippets/`: Lua plugin entry
- `~/.local/bin/rex-snippets`: panel/bridge binary
- `~/.local/share/rex-snippets/snippets.json`: snippet records
- `~/.local/share/rex-snippets/settings.json`: panel settings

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
