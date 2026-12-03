# Linux 商店包：本地预览

Flatpak 与 Snap 使用同一份 GTK 桌面源码、应用 ID `io.github.k0zino.WriterCopilot`、图标和 AppStream 元数据。现有 `.deb` 仍单独构建。以下是本地预览流程，**不会注册商店名称、上传包或发布**。

## Flatpak

安装 `flatpak`、`flatpak-builder` 和宿主机 Cargo。GNOME 51 SDK 使用 Freedesktop 26.08 的 Rust 扩展：

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
  org.freedesktop.Sdk.Extension.rust-stable//26.08
bash packaging/build-store.sh flatpak
flatpak install --user "./dist/stores/writercopilot-$(flatpak --default-arch).flatpak"
flatpak run --branch=preview io.github.k0zino.WriterCopilot
```

脚本只复制工作区中的源码、打包文件和内置测试样稿，不复制 `target/`、`dist/` 或实际文稿。宿主机 `cargo vendor --locked` 准备依赖，应用在 SDK 内用 `--offline` 构建。Flatpak 没有整个主目录或宿主文件系统权限；优先从应用菜单选择「打开项目目录」授权。单独打开一个文件不会授权它的同级文件和目录。

## Snap

准备支持 `core26` 的 Snapcraft 和已初始化的 LXD。用容器构建，不在宿主机安装构建依赖：

```sh
snapcraft expand-extensions
bash packaging/build-store.sh snap
sudo snap install --dangerous ./dist/stores/writercopilot_0.1.0_amd64.snap
snap run writercopilot
```

`--dangerous` 只用于安装本地未签名包；仍使用 `strict` 隔离，不需要 `--devmode` 或 `classic`。此预览使用 GNOME 扩展，以及用于本地文稿和模型请求的 `home`、`network` 接口。尚不默认授予可移动磁盘访问。

## 真机验收与上架前检查

Linux amd64 的 Flatpak 预览包已验证 `--version`、GTK 窗口启动、沙箱内 PDF 渲染，以及对 Portal 授权测试目录的读取、备份和临时文件原子替换。后者是权限检查，不代替图形界面中的审阅写回测试。Snap 已通过 `snapcraft expand-extensions`，仍需在 LXD 中打包并实测。

- [ ] 用可丢弃的测试项目打开 Markdown、LaTeX 和 DOCX；接受一次手动修改，检查原稿写回，以及 `.writercopilot` 的备份、项目记忆和模板。Flatpak 必须从目录选择器测试；Snap 要测试严格隔离下的行为。
- [ ] 打开带本地图片的 Markdown，确认预览可读；加载已有的多页 PDF，确认翻页、缩放和中文正确。两份配方都纳入 PDF 预览所需的 Poppler。首版预览**不内置 TeX 引擎**：在应用外编译，再在排版页载入 PDF。不能靠宿主机的 `PATH` 为沙箱提供命令。
- [ ] 用测试端点验证按需模型调用，核对所发送的选区和上下文。不要把 API Key 写进配方或打包日志。
- [x] 项目已采用 **MIT OR Apache-2.0**，根目录有 `LICENSE-MIT` / `LICENSE-APACHE`，AppStream 的 `project_license` 和 Cargo/Snap 元数据已同步；元数据自身的 `CC0-1.0` 不是应用许可证。
- [ ] 检查 Rust、Poppler 及 Snap 所带系统库的再分发说明和源代码提供义务，确认 Flatpak/Snap 内的第三方 notices 完整。
- [ ] 创建与包匹配的公开发布版本。将 Flatpak 配方里的本地 `source` 换成固定提交和可公开下载、校验的离线依赖源，再跑 Flathub lint。Snap 保持 `grade: devel`，待严格模式验收完成后再评估发布到正式渠道。
