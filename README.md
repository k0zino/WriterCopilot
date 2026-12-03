<div align="center">

<img src="packaging/linux/io.github.k0zino.WriterCopilot.svg" width="112" alt="Writer Copilot 图标">

# Writer Copilot

**把一句原稿，改到刚刚好。**

以原稿为中心的改稿工作台：选中一句，手动修改或请求模型建议，先对照原文审阅，只有接受后才写回原格式。

本地优先 · 审阅后写回 · 不依赖浏览器运行时

<a href="https://github.com/k0zino/WriterCopilot/actions/workflows/linux-ci.yml"><img src="https://github.com/k0zino/WriterCopilot/actions/workflows/linux-ci.yml/badge.svg?branch=main" alt="Linux CI"></a>
<a href="https://github.com/k0zino/WriterCopilot/actions/workflows/cross-platform.yml"><img src="https://github.com/k0zino/WriterCopilot/actions/workflows/cross-platform.yml/badge.svg?branch=main" alt="Windows and macOS builds"></a>
<a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-2ea043.svg" alt="MIT OR Apache-2.0"></a>
<img src="https://img.shields.io/badge/rust-1.88%2B-dea584.svg?logo=rust&logoColor=white" alt="Rust 1.88+">
<img src="https://img.shields.io/badge/GTK-4.16%2B-4a86cf.svg" alt="GTK 4.16+">

[功能](#features) · [工作流](#workflow) · [快速开始](#quick-start) · [截图](#screenshots) · [快捷键](#shortcuts) · [平台](#platforms) · [开发](#development)

</div>

![正文里圈选一个句子，在侧栏审阅修改](docs/desktop-preview.png)

> 在正文里圈选一句，侧栏会先展示原文与建议的差异；接受后才写回原稿，并保留可恢复的备份。

<a name="features"></a>

## 为什么是 Writer Copilot

大多数写作软件擅长“从空白开始写”，但改稿发生在另一条路径上：你已经有原稿，只想把某一句说得更清楚，同时不破坏引用、公式、格式和上下文。

Writer Copilot 围绕这条路径设计：

- **选中什么，就只改什么。** 一次建议只作用于一个段落内的选区，不自动重排全文。
- **先审阅，再写回。** 原文与建议并排显示，接受、拒绝或继续调整都在写盘之前完成。
- **没有模型也能用。** 不配置任何端点，仍然可以手动改稿并走完整审阅流程。
- **原稿是唯一事实来源。** 写回前再次校验磁盘文件，外部修改不会被静默覆盖。
- **备份可以恢复。** 每次写回前保留旧版本；恢复备份本身也会先备份当前版本。
- **本地优先。** 不需要浏览器、Electron 或 Python 运行时；模型请求只在明确操作时发出。

## 功能一览

| 能力 | 说明 |
|---|---|
| **三种文稿格式** | Markdown、LaTeX、DOCX。内容页显示结构，排版页保留源码编辑与预览。 |
| **段落内圈选** | 点击定位整段，也可以拖选一句话或几个字；引用、公式、格式边界会成为受保护标记。 |
| **差异审阅** | 原文与建议分段高亮；建议不落盘，接受后才写回。 |
| **手动改稿** | 不连接模型也能改；手动输入同样经过标记校验和结构校验。 |
| **模型按需调用** | 兼容 OpenAI Chat Completions；只在点击「生成建议」或按 `a` 时发送选区。 |
| **独立润色** | 默认不发送项目记忆、相邻段落或历史对话；关闭独立模式后才附带上下文。 |
| **项目记忆 / 模板 / 技能** | 随项目保存术语、文风和提示词；`SKILL.md` 只作为提示文本读取，不执行脚本。 |
| **备份与恢复** | 按文稿相对路径隔离备份；桌面和 TUI 都可以选择历史版本恢复。 |
| **排版预览** | Markdown 即时预览；LaTeX 可编译或载入 PDF；DOCX 分页和样式交给外部编辑器。 |
| **配色系统** | 内置「纸本」「青瓷」「石墨」「峡湾」「暮色」，支持导入 Ptyxis `.palette`。 |
| **桌面 + TUI + 鸿蒙** | 共享 Rust 文稿内核；桌面用 GTK4 / libadwaita，终端用 Crossterm，鸿蒙用 ArkUI 预览。 |

<a name="workflow"></a>

## 工作流

```mermaid
flowchart LR
    A[打开原稿] --> B[选中一句]
    B --> C{怎么改？}
    C -->|手动输入| D[建议草稿]
    C -->|按需请求模型| D
    D --> E[原文 / 建议差异]
    E -->|接受| F[校验磁盘原稿]
    F --> G[备份当前版本]
    G --> H[原子写回并重新解析]
    E -->|拒绝或调整| C
```

写回不是“把文本塞回文件”这么简单：应用会确认选区偏移、确认磁盘稿件仍是审阅时的版本、写入备份，再通过临时文件替换目标文件。若选区会改变段落结构或越过受保护边界，建议会被拒绝。

<a name="quick-start"></a>

## 快速开始

### 安装发行包

Linux x86_64 的桌面 `.deb` 与不链接 GTK 的 TUI 压缩包可从 [GitHub Releases](https://github.com/k0zino/WriterCopilot/releases) 下载。安装、校验和依赖说明见 [v0.1.0 发布说明](packaging/release-notes/v0.1.0.md)。

> 预编译包目前对应 v0.1.0；`main` 分支已经包含模型设置、备份恢复等更新，想体验最新功能请从源码构建。

Flatpak 与 Snap 的本地预览配方见[商店包预览](docs/linux-stores.md)，尚未上架。

### 从源码运行

需要 Rust 1.88+。桌面构建还需要 GTK ≥ 4.16、libadwaita ≥ 1.6 的开发包与 `pkg-config`。

```sh
# Debian / Ubuntu 桌面依赖
sudo apt install pkgconf libgtk-4-dev libadwaita-1-dev

# 可选：PDF 预览与 LaTeX 编译
sudo apt install poppler-utils texlive-latex-base

# 桌面版
cargo run --locked -- examples/改稿示例.md

# TUI：不链接 GTK
cargo run --locked --no-default-features -- --tui examples/改稿示例.md
```

也可以把项目目录传给程序，再从桌面窗口打开文稿。示例目录包含 Markdown、LaTeX、DOCX 各一份；**不配置模型也能用「手动改」试完整个审阅流程。**

<details>
<summary><strong>其他平台依赖</strong></summary>

- **macOS**：`brew install gtk4 libadwaita pkgconf`，然后使用同一套 Cargo 命令。详见 [gtk-rs macOS 指南](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_macos.html)。
- **Windows**：TUI 可用原生 Rust 工具链加 `--no-default-features`。图形版优先使用 MSYS2 **UCRT64** 的 MinGW Rust、`pkgconf`、GTK4 和 libadwaita；若使用 MSVC + gvsbuild，需准备 ABI 匹配的 libadwaita，不要混用两套工具链。
- **鸿蒙 PC**：使用 ArkUI 原生工作台，构建方式见 [`harmony/README.md`](harmony/README.md)。

</details>

## 使用方式

### 内容页与排版页

- **内容页**只显示标题、段落、列表等结构。点击定位整段，也能在段内拖选文字。
- **排版页**单独编辑 Markdown / LaTeX 源码，不调用模型；只有「保存排版」才写回原稿。
- DOCX 的分页和样式继续交给 Word 等外部编辑器，应用只修改主文档正文中的文字节点，并保留 ZIP 中的其他部件。
- PDF 预览需要 `pdfinfo` / `pdftoppm`（Debian / Ubuntu 的 `poppler-utils`）；LaTeX 编译还需要对应的 TeX 引擎能从 `PATH` 找到。

### 项目记忆、模板与技能

项目数据保存在 `.writercopilot/`：

```text
.writercopilot/
├── memory.md        # 作者维护的术语、文风和背景
├── templates.json   # 具名提示词模板
├── skills/          # 导入的 SKILL.md 提示文本
└── backups/         # 按文稿相对路径分组的写回备份
```

默认的「独立润色」只发送选区、本次提示和明确选择的模板 / 技能，不发送项目记忆或附近正文。关闭独立模式后，才会附带项目记忆和相邻段落。

`SKILL.md` 只读取提示文本；应用不会执行其中的脚本，也不会加载它提到的工具。用 Git 管理项目时，可以把 `.writercopilot/` 加进忽略列表。

### 备份与外部修改

- 接受建议或保存排版前，应用会再次检查磁盘原稿；外部修改会阻止覆盖。
- 每次写回前保留旧版本；桌面菜单提供「恢复最近备份…」「从备份文件恢复…」「打开备份目录…」。
- TUI 按 `u` 选择历史备份并恢复。
- 恢复前会先把当前版本再备份一次，因此恢复本身也可以撤回。

### 模型连接

桌面版从「模型设置…」填写，TUI 按 `s`。设置保存在用户配置目录的 `model.json`，也可以用环境变量覆盖：

```sh
export WRITER_BASE_URL=http://127.0.0.1:11434/v1
export WRITER_MODEL=your-installed-model
# 需要凭据的服务可设置 WRITER_API_KEY。
cargo run --locked -- examples
```

- 远程端点使用 HTTPS；本机回环地址允许 HTTP。
- `model.json` 在 Unix 上以 `0600` 权限创建；来自 `WRITER_API_KEY` 的密钥不会写入文件。
- 只有点击「生成建议」或按 `a` 才会发出请求。
- 「取消等待」会停止界面等待并忽略迟到结果，但已经发出的 HTTP 请求可能仍在服务端完成或计费。

<a name="screenshots"></a>

## 截图

<table>
  <tr>
    <td width="50%"><img src="docs/desktop-preview.png" alt="在正文中圈选句子并在侧栏审阅"></td>
    <td width="50%"><img src="docs/palette-preview.png" alt="浅色与深色配色方案预览"></td>
  </tr>
  <tr>
    <td align="center"><sub>圈选一句，对照原文审阅建议</sub></td>
    <td align="center"><sub>配色方案即时预览正文、选区与差异颜色</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/markdown-preview.png" alt="Markdown 源码与实时预览"></td>
    <td width="50%"><img src="docs/latex-preview.png" alt="LaTeX 编译后的 PDF 预览"></td>
  </tr>
  <tr>
    <td align="center"><sub>Markdown 即时预览，不加载远程资源</sub></td>
    <td align="center"><sub>LaTeX 编译预览，支持翻页和缩放</sub></td>
  </tr>
</table>

<a name="shortcuts"></a>

## 快捷键

### 桌面

| 快捷键 | 操作 |
|---|---|
| `Ctrl+O` / `Ctrl+Shift+O` | 打开文稿 / 打开项目目录 |
| `Ctrl+R` | 重新载入并刷新文件列表 |
| `Ctrl+Shift+B` | 收起或显示文稿列表 |
| `Ctrl+Shift+F` | 聚焦文稿筛选 |
| `Ctrl+1` / `Ctrl+2` | 切换内容 / 排版 |
| `Ctrl+S` | 保存排版草稿 |
| `Ctrl+Enter` | 生成建议 |
| `Ctrl+M` / `Ctrl+Shift+M` | 项目记忆 / 模型设置 |
| `Ctrl+Shift+T` | 配色方案 |

### TUI

| 键 | 用途 |
|---|---|
| `↑` / `↓` | 定位段落；排版页滚动 |
| `←` / `→`、`v` | 移动光标、开始或清除段内选区 |
| `a` / `e` | 生成建议 / 手动改（排版页编辑源码） |
| `F2` | 提交当前编辑框；审阅内 `y` 接受、`n` 拒绝 |
| `i` / `x` | 编辑本次提示 / 切换独立润色 |
| `s` / `t` | 模型设置 / 配色方案 |
| `m` / `p` / `k` | 项目记忆 / 模板 / 技能 |
| `u` | 选择历史备份并恢复 |
| `Tab` / `o` / `O` | 切换内容、排版 / 在外部打开源稿 / 打开同名 PDF |
| `f` / `g` / `r` | 选择文稿（可筛选）/ 打开路径 / 重新载入并刷新列表 |
| `?` / `q` | 帮助 / 退出 |

## 配色方案

点桌面右上角的外观图标，或从菜单打开「配色方案」。像 Ptyxis 一样通过色样选择，正文、侧栏、选区、按钮和差异标记即时换色。选择会记住；「跟随系统」撤销应用内配色覆盖，不修改系统 GTK 设置。

内置「纸本」「青瓷」「石墨」「峡湾」「暮色」，也可导入 Ptyxis 的 `.palette`，例如 [`examples/ink.palette`](examples/ink.palette)。支持 `[Light]` / `[Dark]` 变体；只提取颜色，不加载外部 CSS。TUI 按 `t` 使用同一配色库。

外观选择和模型设置保存在 Writer Copilot 用户配置目录的 `appearance.json`、`model.json` 和 `palettes/`，可用 `WRITERCOPILOT_CONFIG_DIR` 指定目录，不随文稿项目写盘。如果使用 Rewaita 等 GTK 主题，选择「跟随系统」让它决定窗口颜色；显式选择配色只替换本窗口继承的主题色，不修改 GTK 或 Rewaita 配置。

<a name="platforms"></a>

## 平台状态

| 平台 | 图形版 | 终端版 | 状态 |
|---|---|---|---|
| **Linux x86_64** | GTK4 / libadwaita | Crossterm | 已验证；`.deb` 与 TUI 压缩包已发布 v0.1.0 |
| **Windows x64** | GTK4 开发构建 | MSVC 原生构建 | CI 构建和测试通过；图形界面待真机验证，尚无安装包 |
| **macOS arm64** | Homebrew GTK / libadwaita | 原生构建 | CI 构建和终端测试通过；尚未生成 `.app` 或验证图形工作流 |
| **HarmonyOS PC** | ArkUI 原生预览 | — | 双架构未签名 HAP；未上机验收，详见 [`harmony/README.md`](harmony/README.md) |

更完整的跨平台状态、待验证项和打包路线见：

- [跨平台状态与打包路线](docs/cross-platform.md)
- [Linux 商店包预览](docs/linux-stores.md)
- [鸿蒙 PC 原生预览](harmony/README.md)

<a name="privacy"></a>

## 安全与隐私

- **默认最小上下文**：独立润色只发送选区、本次提示和显式选择的模板 / 技能；不发送项目记忆、相邻正文或历史对话。
- **端点约束**：远程必须 HTTPS；HTTP 只允许本机回环地址；拒绝在 URL 中放置凭据，禁用重定向，并限制超时和响应大小。
- **写回保护**：接受前校验磁盘原稿、使用临时文件原子替换，并保留旧版本备份。
- **密钥处理**：模型配置写入用户目录，Unix 权限为 `0600`；环境变量中的密钥不会复制到配置文件。
- **预览边界**：Markdown 预览不加载远程图片、不执行 HTML / JavaScript；技能文件只作为提示文本读取。
- **TeX 不是安全沙箱**：编译只适合可信文稿。复杂构建、BibTeX / Biber 和未纳入临时目录的资源，请使用原有流程生成 PDF 后再载入。

<a name="development"></a>

## 开发

### 项目结构

```text
src/
├── document.rs        # 文稿快照、选区、受保护标记、写回校验
├── formats/           # Markdown / LaTeX / DOCX 解析与打包
├── model.rs           # Chat Completions 客户端与用户模型配置
├── project.rs         # 项目状态、原子写回、备份、模板、技能
├── review.rs          # 中文友好的字符级差异
├── desktop/           # GTK4 / libadwaita 工作台
├── tui.rs             # Crossterm 终端界面
└── config.rs          # 用户配置目录

harmony/               # ArkUI 原生预览 + Node-API 桥接
packaging/             # deb / Flatpak / Snap / 发布脚本
docs/                  # 截图、平台和商店包文档
```

### 测试与检查

```sh
# GTK-free 与鸿蒙主机测试
cargo test --locked --workspace --no-default-features

# 格式检查
cargo fmt --all -- --check

# 桌面编译（需要 GTK 开发包）
cargo check --locked --features desktop --all-targets

# 图形冒烟：需要图形会话
cargo test --locked gtk_revision_and_live_palette -- --ignored --test-threads=1

# 另需 pdfLaTeX 和 Poppler
cargo test --locked gtk_latex_preview_and_paging -- --ignored --test-threads=1
```

### 构建 Linux 发行包

在 Linux amd64 的 Debian / Ubuntu 环境中安装桌面构建依赖，以及 `dpkg-dev`、`desktop-file-utils`、`appstream`、`binutils`、`jq`：

```sh
WRITER_RELEASE_MAINTAINER='Name <email@example.com>' bash packaging/linux/package.sh
(cd dist/v0.1.0 && sha256sum -c SHA256SUMS)
```

脚本用 `Cargo.lock` 构建，在 `dist/v<version>/` 生成 `.deb`、TUI `.tar.gz`、许可证、说明和校验文件，不会安装或发布。Flatpak / Snap 的本地预览见[商店包预览](docs/linux-stores.md)。

## 当前边界

- 一次建议只在一个段落内，不自动重排段落。
- 正文页不展开 LaTeX `\input` 的多文件视图；预览会收录常见项目内资源，复杂构建请在外部完成。
- DOCX 改写只针对主文档正文的文字节点；分页、样式、修订记录和复杂控件交给 Word。
- Markdown 公式暂以文本显示；不执行 HTML，也不加载远程图片。
- 已发出的模型请求不能被界面真正中止；取消只影响本地等待。
- 长篇 Markdown 的预览、TUI 重排和写回仍在主线程完成；超大项目会有明显等待。
- 鸿蒙 PC 包仍是未签名预览，需要真机和 PC 模拟器验收。

## 参与贡献

欢迎提交 Issue、文档修正和 Pull Request。

- 提交前运行 `cargo test --locked --workspace --no-default-features` 和 `cargo fmt --all -- --check`。
- 修 UI 时尽量在真实 GTK 会话里跑一次图形冒烟测试。
- 请不要把真实未发表稿件、API Key、签名文件或 `.writercopilot/` 数据提交进仓库。
- 第三方依赖和打包相关的改动，请同步检查 `THIRD-PARTY.txt`、许可证和 AppStream 元数据。

## 许可证

Writer Copilot 采用 **MIT OR Apache-2.0** 双许可。你可以按 MIT 或 Apache-2.0 任一许可证使用、修改和分发；完整文本见 [`LICENSE-MIT`](LICENSE-MIT) 和 [`LICENSE-APACHE`](LICENSE-APACHE)。

随包附带的 Rust crate、Poppler、TeX 等第三方组件仍分别遵守它们自己的许可证，详见发行包中的 `THIRD-PARTY` 文件和 [`packaging/linux/copyright`](packaging/linux/copyright)。

<div align="center">
<sub>Rust · GTK4 · libadwaita · Crossterm · ArkUI · 以及很多次“再改一句”</sub>
</div>
