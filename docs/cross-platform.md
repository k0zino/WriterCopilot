# 跨平台现状与验证路线

**同一套源码可以做 Windows / macOS 版，不是同一个可执行文件通用。** 两个平台可以继续使用现有 GTK4 / libadwaita 界面，不必为首个图形版重写。鸿蒙 PC 没有本项目依赖的 GTK 发行环境，单独用 ArkUI，通过 Node-API 复用 Rust 文稿内核。

| 平台 | 终端版 | 图形版 |
| --- | --- | --- |
| Linux x86_64 | 已发行 | 已发行 `.deb` |
| Windows x64 | GitHub Actions 原生 MSVC 构建和无 GTK 测试通过；尚未实测 Windows Terminal | GitHub Actions 的 UCRT64 构建和 `--version` 检查已通过；图形界面和渲染性能待真机验证，尚无安装包 |
| macOS | GitHub Actions 原生构建和无 GTK 测试通过；尚未实测 Mac 终端 | Homebrew GTK / libadwaita 构建和 `--version` 检查已通过；尚未启动图形界面或生成 `.app` |
| 鸿蒙 PC（`2in1`） | 不移植 TUI | [ArkUI 原生工作台](../harmony/README.md)含项目、模型、Markdown 和 PDF；已生成双架构未签名 HAP，另有试验性 pdfLaTeX 构建。未上机验收 |

## Windows / macOS：先验证终端版

在各自平台装 Rust 1.88+。Windows 可用 Rust MSVC 工具链与 Visual Studio C++ Build Tools / Windows SDK；macOS 用本机架构的 Rust 和 `xcode-select --install`。运行：

```sh
cargo test --locked --no-default-features
cargo build --release --locked --no-default-features
```

在 Windows Terminal / PowerShell 运行 `./target/release/writercopilot.exe --tui 'examples/改稿示例.md'`，或在 Mac 的终端运行 `./target/release/writercopilot --tui examples/改稿示例.md`。建议先复制示例再改。`--tui` 是启动方式，只有构建时加 `--no-default-features` 才不链接 GTK。测试通过后可先发这种终端二进制，但它不等同于双击可用的图形应用。

## 图形版：先原生试跑，再制作安装包

- **Windows：**用 [MSYS2 UCRT64](https://www.msys2.org/docs/environments/) shell。按 MSYS2 提示完成 `pacman -Syu`（如提示重启终端，重启后继续更新），再执行 `pacman -S --needed mingw-w64-ucrt-x86_64-{rust,toolchain,pkgconf,gtk4,libadwaita}`。确认 `cargo`、`rustc` 和 `pkg-config` 来自同一套工具链。不要把 MSVC 链接器与 UCRT64 包混用。常见的 MSVC / gvsbuild GTK 路线还得另备 ABI 匹配的 libadwaita。
- **macOS：**运行 `brew install gtk4 libadwaita pkgconf`。Homebrew 与 Rust 使用相同架构；先构建 Apple Silicon 版，如需 Intel，再用对应运行库单独构建和验证。

两端均需要 `pkg-config --modversion gtk4 libadwaita-1` 显示 GTK ≥ 4.16 和 libadwaita ≥ 1.6。使用同一份源码：

```sh
cargo build --release --locked --features desktop
cargo test --locked gtk_revision_and_live_palette -- --ignored --test-threads=1
```

发行之前还缺两步：

1. **做可搬移的包。** Windows 随程序部署所需 DLL 和 GTK 数据（图标、schema、加载器等）；Mac 把可执行文件、dylib、资源和 `Info.plist` 放进 `.app`，修正库路径。两端都要在**没有 MSYS2 / Homebrew** 的干净机器上从 Explorer / Finder 启动验证。对外发布再处理 Windows 签名或 [macOS Developer ID 签名与公证](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)。当前实现支持从界面打开文件，不承诺 Finder 文件关联或拖到 Dock 图标。
2. **验证用户工作流。** 测试中文输入/圈选、键盘快捷键、缩放和深色主题；在带空格和中文的路径试 Markdown、LaTeX、DOCX 打开与写回，包括外部修改或被其他程序锁定。TeX / Poppler 是排版预览的可选工具，需确认图形进程可发现它们。桌面「模型设置…」和 TUI `s` 现在会把端点和模型名保存到用户配置目录；从 Finder / Explorer 启动时不必依赖终端环境变量。环境变量仍可覆盖已保存字段；正式发图形包前，仍宜把密钥迁移到系统凭据存储。

## 待办：Windows 真机验证 GTK 渲染

[Windows 构建工作流](https://github.com/k0zino/WriterCopilot/actions/workflows/cross-platform.yml) 没有打开图形界面。`e772b00` 的 Windows 图形产物使用 GTK 4.24.2 / libadwaita 1.10.0；这个 GTK 版本在 Win32 上[默认关闭 DirectComposition](https://github.com/GNOME/gtk/blob/4.24.2/gdk/win32/gdkdisplay-win32.c#L511-L522)，按默认配置启动预期用 Cairo 软件渲染。换了 GTK 版本后以实测日志为准。

- [ ] 在 Windows x64 真机下载对应提交的 `writercopilot-gtk-dev-windows-x86_64` 产物，或用上面的 UCRT64 流程重新构建。CI 产物不附带 GTK 运行库；用 `BUILD.txt` 核对版本，并在本次 PowerShell 的 `PATH` 中加入对应的 UCRT64 `bin`（默认安装位置为 `C:\msys64\ucrt64\bin`），不要改全局环境。记下提交、GTK / libadwaita 版本、Windows 版本、显卡及驱动、分辨率和缩放比例。
- [ ] 从程序目录分别启动默认、Vulkan 和 OpenGL 模式。每次先退出应用再执行下一组，不带 `--tui` 或 `--version`：

  ```powershell
  # 默认模式：在 GTK 4.24.2 上预期为 Cairo
  $env:GSK_DEBUG = 'renderer'
  Remove-Item Env:\GDK_DEBUG, Env:\GSK_RENDERER -ErrorAction SilentlyContinue
  .\writercopilot.exe

  # 实验性 Vulkan
  $env:GDK_DEBUG = 'dcomp'
  $env:GSK_RENDERER = 'vulkan'
  .\writercopilot.exe

  # 实验性 OpenGL（保留上面的 dcomp 设置）
  $env:GSK_RENDERER = 'gl'
  .\writercopilot.exe
  ```

  记录日志里的 `GskCairoRenderer`、`GskVulkanRenderer` 或 `GskGLRenderer`；设了变量但仍显示 Cairo，记作回退，不算 GPU 加速成功。可在任务管理器查看应用进程的「GPU 引擎」辅助确认。关闭测试终端即可清除这些临时设置。
- [ ] 用同一篇长中文文稿、同一窗口大小和缩放比例，比较连续滚动、输入／圈选、缩放和拖动窗口大小的响应。能测高 DPI 时再做一轮，留意黑边、闪烁、空白和崩溃。记录每种模式的实际渲染器和结果。
- [ ] 根据结果决定是否提供「实验性 GPU 启动」选项。默认软件渲染若达不到可用水平，先保留开发预览，不用强制开启 DirectComposition 兜底；单台机器通过也不作为默认开启的依据。

参考：[gtk-rs 的 Windows 指南](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_windows.html) · [macOS 指南](https://gtk-rs.org/gtk4-rs/stable/latest/book/installation_macos.html) · [MSYS2 的 libadwaita 包](https://packages.msys2.org/package/mingw-w64-ucrt-x86_64-libadwaita) · [Homebrew 的 libadwaita 包](https://formulae.brew.sh/formula/libadwaita)。
