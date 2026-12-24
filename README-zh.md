<p align="center">
  <a href="README.md">English</a> | <a href="README-zh.md">中文</a>
</p>

# rex-snippets

Rex 的 Snippet 管理插件。

一个常驻悬浮窗面板，用来保存、搜索、插入和运行常用命令。由 Lua 插件入口、
Rust 桥接进程和 ratatui TUI 组成。

## 功能

- 悬浮窗面板（`ctrl+alt+i` 开关）
- 按名称 / 标签 / 命令 / 说明搜索
- 新建、编辑、删除 Snippet（删除有确认）
- 插入到聚焦终端（不回车），或立即运行
- 选中或鼠标悬浮时显示行内操作（插入 / 运行 / 编辑 / 删除）
- 设置：悬浮窗比例、语言、删除前确认
- 鼠标与键盘操作，交互模型与 rex-ssh 面板一致
- 纯 JSON 存储：`~/.local/share/rex-snippets/snippets.json`

## 依赖

- Rex 服务器（本地 Unix socket，Linux / macOS）
- 从源码构建时需要 Rust 工具链

## 安装

```sh
./install.sh --from-source
```

安装脚本会复制 Lua 插件到 `~/.config/rex/rex-snippets/`，安装二进制
`~/.local/bin/rex-snippets`，初始化数据目录，在 `~/.config/rex/init.lua` 写入
managed `require("rex-snippets").setup{}` 块，并重载 Rex 配置。

## 配置

```lua
require("rex-snippets").setup{
  key = "ctrl+alt+i",     -- 开关快捷键（false 关闭）
  overlay_ratio = 0.70,   -- 面板宽高占窗口比例
  language = "auto",      -- "auto" | "zh-CN" | "en-US"
}
```

面板里改的设置会写到 `~/.local/share/rex-snippets/settings.json`，优先于 `setup{}`。

## 使用

| 按键 | 作用 |
| --- | --- |
| `j`/`k`/方向键、PgUp/PgDn | 移动选择 |
| `Enter` | 把命令插入到聚焦终端（不回车） |
| `Ctrl+R` | 插入并回车运行 |
| `/` | 搜索（`Ctrl+U` 清空） |
| `n` | 新建 Snippet |
| `e` | 编辑选中项 |
| `d` | 删除选中项 |
| `s` | 设置 |
| `?` | 帮助 |
| `q`/`Esc` | 关闭面板 |

行被选中或鼠标悬浮时显示 `↵ ▶ ✎ ×`，可点击；双击行可直接插入。

## 文件

- `~/.config/rex/rex-snippets/`：Lua 插件入口
- `~/.local/bin/rex-snippets`：面板/桥接二进制
- `~/.local/share/rex-snippets/snippets.json`：Snippet 数据
- `~/.local/share/rex-snippets/settings.json`：面板设置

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
