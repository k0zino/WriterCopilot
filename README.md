# Writer Copilot

以原稿为中心的改稿工作台。桌面版用 **Rust + GTK4 / libadwaita**，终端版用 **Rust + Crossterm**。两个界面共享文档、选区、审阅写回、模型和项目状态，不需要浏览器、Electron 或 Python 运行时。

![正文里圈选一个句子，在侧栏审阅修改](docs/desktop-preview.png)

## 安装发行包

Linux x86_64 的桌面 `.deb` 与不链接 GTK 的 TUI 压缩包可从 [GitHub Releases](https://github.com/k0zino/WriterCopilot/releases) 下载。安装和校验见 [v0.1.0 发布说明](packaging/release-notes/v0.1.0.md)。桌面包可从应用菜单启动；如要在已安装的示例上试写回，先把 `/usr/share/doc/writercopilot/examples/` 复制到可写目录。

## 从源码运行

在项目根目录运行。需要 Rust 1.88+；桌面构建还需要 GTK ≥ 4.16、libadwaita ≥ 1.6 的开发包与 `pkg-config`。示例目录有 Markdown、LaTeX、DOCX 各一份。

```sh
# 桌面
cargo run --locked -- examples/改稿示例.md

# TUI 单独构建，不链接 GTK
cargo run --locked --no-default-features -- --tui examples/改稿示例.md
```

也可以传入文稿项目目录，或在桌面窗口里打开项目。**不配置模型也能用「手动改」试完整个审阅流程。**

### 安装依赖和平台状态

**目前在 Linux 验证了桌面与 TUI。** GTK4 在 macOS 和 Windows 有后端，libadwaita 也有对应的开发包；本项目还没有实测这两个平台的桌面行为，或发布原生安装包。

- **Linux**：安装发行版的 GTK4 / libadwaita 和开发包。较新 Debian / Ubuntu 可用 `sudo apt install pkgconf libgtk-4-dev libadwaita-1-dev`，然后运行上面的 Cargo 命令。
- **macOS**：开发试跑可用 `brew install gtk4 libadwaita pkgconf`，再走同一套 Cargo 构建。详见 [gtk-rs 的 macOS 安装指南](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_macos.html)。
- **Windows**：TUI 可用原生 Rust 工具链，使用 `--no-default-features`。桌面开发可在 MSYS2 **UCRT64** 中配套安装 MinGW Rust、`pkgconf`、GTK4 和 libadwaita，或按照 [gtk-rs 的 Windows 指南](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_windows.html)配套使用 MSVC + gvsbuild。不要混用两套工具链的库。发行时仍需分别打包运行库、图标和主题资源。

## 配色方案

点桌面右上角的外观图标，或从菜单打开「配色方案」。像 Ptyxis 一样通过色样选择，正文、侧栏、选区、按钮和差异标记即时换色。选择会记住；「跟随系统」撤销应用内配色覆盖，不修改系统 GTK 设置。

![配色选择器：浅色与深色方案，以实际正文和差异颜色预览](docs/palette-preview.png)

内置「纸本」「青瓷」「石墨」「峡湾」「暮色」，也可导入 Ptyxis 的 `.palette`，例如 [`examples/ink.palette`](examples/ink.palette)。识别 `[Palette]` 中的 `Name`，以及 `Foreground`、`Background`、`Color1`、`Color2`、`Color4`（`#RRGGBB`）；支持 `[Light]` / `[Dark]` 作为两个可选变体。仅提取颜色，不加载外部 CSS。TUI 按 `t` 使用同一配色库；跟随系统时沿用终端的背景和文字配色。

外观选择保存在 Writer Copilot 用户配置目录的 `appearance.json` 和 `palettes/`（可用 `WRITERCOPILOT_CONFIG_DIR` 指定目录），不随文稿项目写盘。

**与 Rewaita 共用**：想让 Rewaita 决定 Writer Copilot 的颜色，选择「跟随系统」。如果 Rewaita 后续换色未立即反映，保存工作后重启 Writer Copilot。显式选择内置或导入的配色时，应用只替换本窗口内继承的主题色，不修改 GTK 或 Rewaita 配置。用户 CSS 若直接为控件指定颜色（例如 `row:selected`），仍然优先；如需独立，可将这类规则限定到目标应用，或用 `window:not(.writer-local-palette) row:selected` 排除正使用自带配色的 Writer Copilot 窗口。

## 改稿工作流

- **内容页**只显示标题、段落、列表等结构。点击定位整段，也能拖选段内几个字或一句话。建议会先展示原文和差异；接受才写回原格式，可以调整或拒绝。
- **排版页**单独编辑并预览 Markdown / LaTeX，不调用模型。DOCX 的分页和样式继续交给外部编辑器。
- 桌面版从标题栏切换「内容 / 排版」，改稿面板只出现在「内容」。左上角图标或 `Ctrl+Shift+B` 可随时收起或恢复文稿列表，窄窗口里文稿列表为浮层。
- **项目记忆**由作者编辑，适合记术语和文章口径。默认「独立润色」只发送选区、本次提示和明确选择的模板 / 技能，不发送记忆、相邻正文或之前的对话。关闭后才附带记忆和附近段落。
- **模板与技能**随项目保存：提示词可存为具名模板；导入 `SKILL.md` 只读取文件的提示文本，不执行脚本或加载其中提到的工具。
- **写回**前验证选区和源稿，磁盘稿件有外部修改时拒绝覆盖；写入前保留原稿备份。建议中的 `⟦数字⟧` 是引用、公式或格式边界，必须原样保留。

项目数据在 `.writercopilot/`（`memory.md`、`templates.json`、`skills/`、`backups/`）。其中可能有未发表稿件或背景资料，如果用 Git 管理项目，可以忽略该目录。

### 桌面排版预览

- **Markdown**：编辑时右侧即时预览标题、列表、引用、代码、表格和项目里的本地图片。不会加载远程图片或执行 HTML；公式暂以文本显示。
- **LaTeX**：选择 pdfLaTeX、XeLaTeX 或 LuaLaTeX 后点「编译预览」，也可点「载入 PDF…」读取已生成的 PDF。有同名 PDF 时会在文件选择器里预选它。PDF 可以翻页和放大。
- 宽窗口可以拖动源码和预览之间的分隔线；窄窗口通过「源码 / 预览」切换。切换页面和预览都不会保存草稿，只有「保存排版」才写回。

[Markdown 排版示例](docs/markdown-preview.png) · [LaTeX PDF 预览示例](docs/latex-preview.png)

PDF 预览需要 `pdfinfo` 和 `pdftoppm`（Debian / Ubuntu 的 `poppler-utils`），编译另需相应 TeX 引擎并能从 `PATH` 找到，例如 `sudo apt install poppler-utils texlive-latex-base` 可用于自带的 `examples/paper.tex`。TeX 仅在手动请求时编译，使用临时目录并禁用 shell escape，但**不是安全沙箱，仅编译可信文稿**。复杂构建、BibTeX/Biber、自定义脚本和未纳入临时目录的资源，请使用原有流程生成 PDF 后载入。

### TUI 键位

| 键 | 用途 |
|---|---|
| `↑` / `↓` | 定位段落；排版页滚动 |
| `←` / `→`、`v` | 移动光标、开始或清除段内选区 |
| `a` / `e` | 生成建议 / 手动改（排版页编辑源码） |
| `F2` | 提交当前编辑框；审阅内 `y` 接受、`n` 拒绝 |
| `i` / `x` | 编辑本次提示 / 切换独立润色 |
| `m` / `p` / `k` | 项目记忆 / 模板 / 技能 |
| `t` | 配色方案 |
| `Tab` / `o` | 切换内容、排版 / 在外部打开 |
| `f` / `g` / `r` | 选择文稿 / 打开路径 / 重新载入 |
| `?` / `q` | 帮助 / 退出 |

### 模型连接

可接 OpenAI 兼容的 **Chat Completions**。例如使用已安装模型的本地 Ollama：

```sh
export WRITER_BASE_URL=http://127.0.0.1:11434/v1
export WRITER_MODEL=your-installed-model
# 需要凭据的服务可设置 WRITER_API_KEY。
cargo run --locked -- examples
```

远程端点使用 HTTPS；只有点击「生成建议」或按 `a` 才发送请求。本地存储不等于本地推理，未发表的稿件请根据实际要求选择模型端点。

## 当前边界与测试

一次建议只在一个段落内，不自动重排段落。正文页不展开 `\input` 的多文件视图；LaTeX 预览可编译引用了常见项目内资源的主文稿。复杂结构可能显示为占位符；DOCX 改写只针对主文档正文的文字节点，保留原 ZIP 中的其他部件。建议先用一份真实稿件的副本试用。

```sh
cargo test --locked --no-default-features
# 图形冒烟：切换工作区、隐藏文稿列表、审阅、配色和 Markdown 预览。
cargo test --locked gtk_revision_and_live_palette -- --ignored --test-threads=1
# 另需 pdfLaTeX 和 Poppler：编译未保存草稿、渲染和翻页。
cargo test --locked gtk_latex_preview_and_paging -- --ignored --test-threads=1
```

### 构建 Linux 发行包

在 Linux amd64 的 Debian / Ubuntu 环境中安装桌面构建依赖，以及 `dpkg-dev`、`desktop-file-utils`、`binutils`、`jq`。运行：

```sh
WRITER_RELEASE_MAINTAINER='Name <email@example.com>' bash packaging/linux/package.sh
(cd dist/v0.1.0 && sha256sum -c SHA256SUMS)
```

脚本用 `Cargo.lock` 构建，在 `dist/v<version>/` 生成 `.deb`、TUI `.tar.gz`、说明与校验文件，不会安装或发布。未指定 `WRITER_RELEASE_MAINTAINER` 时使用本地构建占位值。发布时先确认远端标签指向打包所用源码，再把这两个包和 `SHA256SUMS` 上传到对应的 Release。
