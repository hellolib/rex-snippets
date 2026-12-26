<p align="center">
  <img src="assets/logo/rex-snippets-wordmark.png" alt="rex-snippets" width="560">
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README-zh.md">中文</a>
</p>

[Rex](https://superlogical.com/rex/) 的 Snippet 管理插件。它提供一个面板（侧边栏或浮层，
布局与 rex-ssh 一致），用来保存常用命令，支持搜索、新建 / 编辑 / 删除、插入到聚焦终端以及立即运行。
由 Lua 插件入口、Rust 桥接进程和 ratatui TUI 组成。

## 功能

- 面板支持侧边栏 / 浮层两种布局（macOS 用 `cmd+option+i`，Linux 用 `ctrl+alt+i` 开关），
  顶栏「布局」按钮或 `l` 键切换；侧边栏停靠在终端旁边，浮层居中显示
- 按名称、标签、命令和备注搜索（`/`，`Ctrl+U` 清空）
- 新建、编辑、删除 Snippet，带校验和删除确认
- 表单内命令支持多行编辑（`Enter` 插入换行）
- 把命令插入到聚焦终端但不回车（`Enter`），或写入并回车立即运行（`Ctrl+R`）
- 选中或鼠标悬浮时显示行尾操作：`↵ 插入`、`⏵ 运行`、`✎ 编辑`、`× 删除`；
  双击行可直接插入
- 标签在列表中跟在名称后面以暗色 `#tag` 展示，详情中同样展示
- 设置：面板布局（侧边栏 / 浮层）、侧边栏比例或悬浮窗比例（0.05–0.90）、语言、删除前确认
- 关于弹窗（`?` 或右下角 `i`）：显示版本号、GitHub 仓库链接和可滚动的使用帮助
- 鼠标与键盘操作（点击、悬浮、滚轮、`PgUp`/`PgDn`、弹窗）
- 中英双语界面（`en-US` / `zh-CN`），纯 JSON 存储：
  `~/.local/share/rex-snippets/snippets.json`

## 依赖

- Rex 服务器（本地端点：Linux / macOS 为 Unix socket，Windows 为命名管道或回环 TCP）
- **插入 / 运行命令依赖 Rex 服务器 1.1.0-preview（API rev 69）及以上版本**提供的终端
  `input` 方法；Rex 1.0.x stable 没有该方法，此时插入 / 运行会失败，但浏览、搜索和编辑
  Snippet 仍可用
- 从源码构建时需要 Rust 工具链

## 安装

从源码目录安装：

```sh
./install.sh --from-source
```

从 GitHub 安装（Linux / macOS 会下载预编译产物并校验 `SHA256SUMS`）：

```sh
curl -fsSL https://github.com/hellolib/rex-snippets/releases/latest/download/install.sh | bash
```

安装脚本会复制 Lua 插件到 `~/.config/rex/rex-snippets/`，安装二进制
`~/.local/bin/rex-snippets`，初始化数据目录，在 `~/.config/rex/init.lua` 写入
managed `require("rex-snippets").setup{}` 块，并重载 Rex 配置。`rex-snippets init`
（安装脚本也会调用）会把 Lua 插件嵌入二进制，再写出插件文件和标记块。

macOS：安装方式与上面相同，release 里提供 `rex-snippets-macos-aarch64` 和
`rex-snippets-macos-x86_64`；`./install.sh --from-source` 则用本地 Rust 工具链编译。
如果 `rex` 不在 `PATH` 中，安装脚本和插件会回退到 `Rex Server.app` 自带的 CLI，
默认快捷键是 `cmd+option+i`。

Windows 下使用 PowerShell 安装：

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
# 或直接从 release 安装：
irm https://github.com/hellolib/rex-snippets/releases/latest/download/install.ps1 | iex
```

`install.ps1` 会下载 `rex-snippets-windows-x86_64.exe`（或使用
`REX_SNIPPETS_BIN_SRC`），校验 `SHA256SUMS`，安装到
`%LOCALAPPDATA%\Programs\rex-snippets\rex-snippets.exe`。插件代码位于
`%APPDATA%\rex\rex-snippets`，数据位于 `%LOCALAPPDATA%\rex-snippets`。

## 配置

默认快捷键在 macOS 上是 `cmd+option+i`，在 Linux 上是 `ctrl+alt+i`。可在
`~/.config/rex/init.lua` 中覆盖：

```lua
require("rex-snippets").setup{
  key = "cmd+option+i",      -- macOS 用 cmd+option+i，Linux 用 ctrl+alt+i（false 关闭）
  panel_layout = "overlay",  -- "sidecar" 侧边栏 | "overlay" 浮层（默认 overlay）
  panel_ratio = 0.30,        -- 侧边栏宽度占比（panel_layout = "sidecar" 时生效）
  overlay_ratio = 0.70,      -- 浮层宽高占窗口比例（panel_layout = "overlay" 时生效）
  language = "auto",      -- "auto"、"zh-CN" 或 "en-US"
}
```

面板里改的设置会写到 `~/.local/share/rex-snippets/settings.json`，优先于 `setup{}`
（优先级：默认值 < `setup{}` < `settings.json`）。

环境变量覆盖：`REX_CONFIG`、`XDG_CONFIG_HOME`、`XDG_DATA_HOME`、
`REX_SNIPPETS_CODE_DIR`、`REX_SNIPPETS_DATA_DIR`、`REX_SNIPPETS_INIT_LUA`、
`REX_SNIPPETS_BIN`、`REX_SNIPPETS_LANG`。

图标：面板只使用纯文本 Unicode 符号（`↵`、`⏵`、`✎`、`×`、`⌕`、`⚙`、`i`、`+`），
不依赖 Nerd Font 或彩色 emoji 字体。

## 使用

使用 `ctrl+alt+i`（Linux）/ `cmd+option+i`（macOS）或 `rex_snippets_open` 动作打开面板。
顶栏按钮包括：新建（`+`）、布局、
设置、搜索；宽屏显示图标+文字，窄屏折叠为图标。右下角的关于按钮使用简单的 `i` 符号，
显示版本号、仓库链接和可滚动的使用帮助。

| 按键 | 作用 |
| --- | --- |
| `j`/`k`/方向键、`PgUp`/`PgDn` | 移动选择 |
| `Enter` | 把命令插入到聚焦终端（不回车） |
| `Ctrl+R` | 插入并回车运行 |
| `/` | 搜索（`Ctrl+U` 清空，`Esc` 清空并关闭） |
| `n` | 新建 Snippet |
| `e` | 编辑选中项 |
| `d` | 删除选中项 |
| `s` | 设置 |
| `?` | 关于 / 帮助 |
| `q` / `Esc` | 关闭面板 |

表单项：`名称`（非必填）、`命令`（必填，圆角多行框，`Enter` 插入换行）、`标签`、
`备注`（放在最后）。标签用逗号或分号（`,` / `;`，全角亦可）分隔。`Tab`/`↑↓` 切换字段，
`Ctrl+S` 保存，`Esc` 取消，底部为 `取消` / `保存`。

详情区：标题（名称）、分隔线，以及标签对齐的字段：`标签`、`更新`、`命令`、`备注`。

版本：`rex-snippets version`、`-V` 或 `--version` 输出 `rex-snippets <版本号>`。

## 文件

- `~/.config/rex/rex-snippets/`：Lua 插件入口（`init.lua`、`bridge.lua`）；
  Windows 为 `%APPDATA%\rex\rex-snippets`
- `~/.local/bin/rex-snippets`：面板/桥接二进制；
  Windows 为 `%LOCALAPPDATA%\Programs\rex-snippets\rex-snippets.exe`
- `~/.local/share/rex-snippets/snippets.json`：Snippet 数据；
  Windows 为 `%LOCALAPPDATA%\rex-snippets`
- `~/.local/share/rex-snippets/settings.json`：面板设置
- `assets/logo/`：logo 资源（应用图标、吉祥物、wordmark、深浅横幅）

## 开发

```sh
cargo check --offline
cargo test --offline
cargo build --release --offline
```

## 卸载

```sh
./uninstall.sh           # 保留数据目录
./uninstall.sh --purge   # 一并删除数据目录
```

## License

MIT
