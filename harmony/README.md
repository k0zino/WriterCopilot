# Writer Copilot · 鸿蒙 PC

这是面向 **HarmonyOS PC（`2in1`）** 的 ArkUI 原生工作台，通过 Node-API 复用桌面版的 Rust 文稿内核，不依赖 GTK 或手机兼容层。使用 [HarmonyOS SDK 26.0.0 Release](https://developer.huawei.com/consumer/en/doc/harmonyos-releases/overview-2600/)（对应鸿蒙 7.0 稳定版开发工具）构建，常规包的最低系统为 **HarmonyOS 6.1.1（API 24）**，包含 `arm64-v8a` 和 `x86_64`。目前验证了宿主测试和 HAP 打包，**未签名、未在真机或 PC 模拟器运行**，不能当作已验收的发行版。

## 主版本能力对照

| 功能 | 鸿蒙 PC 实现 |
| --- | --- |
| Markdown、LaTeX、DOCX 阅读与改稿 | 滚动阅读、段落导航、鼠标圈选、保护引用／公式／格式边界、差异高亮、接受或拒绝。单文件只读导入，修改后另存新副本。 |
| 项目 | 用系统 Picker 打开本机目录，浏览文稿，读写 `.writercopilot` 项目记忆、模板和技能。接受建议或保存排版时检查磁盘原稿，并使用备份和原子写回。权限失效时须重新选取。 |
| 模型 | OpenAI 兼容 Chat Completions；远程使用 HTTPS，HTTP 仅限本机回环地址。模型仅在点「生成建议」时调用。默认「独立润色」只发送选区、本次提示和明确选择的模板／技能；关闭后才附带相邻正文及项目记忆。`SKILL.md` 只当提示文本，不执行脚本。 |
| 模型设置／外观 | 配置可仅本次使用，或存到系统 Asset Store（不跨设备同步、不写入文稿）。内置配色、跟随系统和 Ptyxis `.palette` 导入，配色保存至本机。 |
| Markdown 排版 | 编辑时实时离线预览。支持标题、引用、代码、表格和有大小限制的项目内 PNG／JPEG；不加载远程图片、不执行 HTML 或 JavaScript。单文件授权不用于访问相邻图片。 |
| PDF／DOCX 排版 | 在具备 PDF Kit 的系统上可打开本机或项目同名 PDF，支持翻页、缩放；没有 PDF Kit 时可选本机 PDF 交给外部应用。DOCX 的分页、样式仍由外部编辑器处理。 |
| LaTeX 编译 | 常规包可编辑 LaTeX、查看已生成的 PDF。单独的实验包把 **pdfLaTeX** 接到了「编译预览」按钮，可编译未保存草稿；仅带最小 TeX 数据集，**未支持 XeLaTeX、LuaLaTeX 或完整中文宏包与字体，也未验证鸿蒙上的进程启动**。不能算全面对齐。 |

单文件的「导出副本」以独占创建写入本机新文件；不会覆盖原文件或已有副本。数据写入中断可能留下不完整的新文件，但草稿仍保留。未接受的建议、未保存的排版／记忆、以及未导出的单文件修改不会持久化。切换稿件或通过系统标题栏关闭前会尝试提示；强制退出无提示。

## 从源码构建

准备 Huawei HarmonyOS **26.0.0 Release command-line-tools**、JDK 17+、Rust 1.88+、Python 3，并安装与 Rust 编译器相匹配的两套 OHOS 标准库。在 Linux x86_64 验证了以下流程：

```bash
rustup target add aarch64-unknown-linux-ohos x86_64-unknown-linux-ohos
export HARMONY_CLI_HOME=/path/to/command-line-tools
# 如有必要，设置 JAVA_HOME 和 DEVECO_SDK_HOME（默认 $HARMONY_CLI_HOME/sdk）。
bash harmony/build.sh
```

`build.sh` 复用根目录 `Cargo.lock`，双架构构建 `libwriter_pc.so` 后运行 Hvigor。若 Linux SDK 工具缺少 `libxml2.so.2` 等动态库，请用 SDK 支持的发行版或安装匹配的兼容运行库。没有提供 SDK、私钥、证书或调试 Profile。

**常规包输出：**`harmony/entry/build/default/outputs/default/entry-default-unsigned.hap`。真机测试须在 DevEco Studio 打开 `harmony/`、配置调试签名并登记目标 PC，再 Run 或使用 `hdc install /path/to/signed.hap`。未签名 HAP 不能直接交给朋友安装；实际对外分发需相应签名与渠道。Writer Copilot 采用 MIT OR Apache-2.0；HAP 对外签名分发前，还应把根目录的 `LICENSE-MIT`、`LICENSE-APACHE` 和第三方 notices 放进安装包。

### 用带「电脑模式」的鸿蒙平板测试

可以先测共享工作流，但「电脑模式」本身不是设备类型，也不会保证 PC 专有能力。[华为模块配置](https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/module-configuration-file/#devicetypes)区分 `tablet` 和 `2in1`。在平板上先到 **设置 → 关于平板** 核对型号及完整系统版本。这个调试包要求 **HarmonyOS 6.1.1（API 24）或更高**；较早系统不在当前包的兼容范围内。

```bash
bash harmony/build.sh --tablet
```

构建会在 `target/harmony/tablet-test.*/` 生成单独的 DevEco 项目和未签名 HAP，保留原 PC 工程不变。调试包只声明 `tablet`，应用名为「Writer Copilot · 平板测试」，包名后缀为 `.tabletpreview`，设置不与 PC 包共用。此构建**不包含** PC 的 pdfLaTeX `.bin` 实验引擎。

1. 平板打开开发者选项和 **USB 调试**，用数据线连接开发电脑并在平板允许调试。用 `hdc list targets` 确认识别；不要公开命令输出里的设备序列号。
2. 在 DevEco Studio 打开脚本打印的 `Local tablet test project` 目录，按[华为真机调试流程](https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/ide-run-device/)为该平板配置调试签名并 Run。未签名 HAP 不能直接装在真机。在另一台开发电脑签名时，保留生成项目内两架构的 `entry/libs/`。
3. 先打开「设备自检」。报告显示型号、版本、系统设备类型和相关能力声明，只在本机生成。普通模式与电脑模式各试一次「试用示例」：长按／鼠标圈选中文与 emoji、修改和审阅，再用测试文件试导出、键盘和窗口缩放。也可测 Markdown、配色和模型。若自检显示目录选择或 PDF Kit 可用，再实际测试读写、翻页与缩放；仅有能力声明不算通过。
4. 平板结果只覆盖在该设备和模式下实际跑过的功能。`2in1` 的窗口行为、目录授权及 `.bin` 启动仍需对应的 PC 包和 `2in1` 设备验收。

### 本地实验：pdfLaTeX

下列步骤仅用于本机开发验收，不是分发流程。实验包最低系统提高到 **SDK 26.0.0 对应的 HarmonyOS 7.0**。它让系统按官方的 [HAP 可执行 `.bin` 规范](https://developer.huawei.com/consumer/en/doc/harmonyos-guides/hap-bin/) 安装两个 ABI 的引擎，并从只读 `resfile` 读 TeX 数据。具体依赖、源码与许可证清单见 [`tex/writer-runtime.md`](tex/writer-runtime.md)。

```bash
sdk="$HARMONY_CLI_HOME/sdk/default/openharmony/native"
work="$HOME/.cache/writer-pdftex-26"
bash harmony/tex/writer-build-pdftex.sh "$sdk" "$work"
bash harmony/tex/writer-smoke-pdftex.sh "$work"
WRITER_PDFLATEX_TEST_WORK="$work" cargo test --locked -p writer_pc host_engine_uses_unsaved_nested_source -- --ignored
WRITER_TEX_BUNDLE="$work/bundle" bash harmony/build.sh
```

脚本在 `target/harmony/experimental-tex.*/` 生成独立 DevEco 项目并打印 HAP 路径，不改变常规配置。正常构建不含 TeX。该引擎禁用 shell escape、只将项目允许类型的文件复制进临时目录，并限制运行时间和输出，但 TeX **不是安全沙箱**。只编译可信文稿及可信项目资源。版本更新、鸿蒙沙箱／启动验证和第三方源码／授权审查完成之前，不发布实验包。

## 验收步骤

```bash
cargo test --locked --no-default-features
cargo test --locked -p writer_pc
unzip -t harmony/entry/build/default/outputs/default/entry-default-unsigned.hap
```

可选用官方 [Emulator 命令行工具](https://developer.huawei.com/consumer/cn/doc/harmonyOS-guides/ide-commandline-emulator)。本机检查时没有已下载的 2-in-1 镜像，`hdc list targets` 为空；安装镜像前请本人阅读并确认华为许可，未代为接受。优先测试下面各项：

1. 在 **2-in-1** PC 或 PC 模拟器启动，点「试用示例」验证 native 模块、中文／emoji 鼠标圈选、输入法、快捷键和窄窗口布局。
2. 复制三种示例到本机测试目录。单文件模式测试多次接受／拒绝、保护标记和只写新副本；对原稿名和既有文件名尝试导出，确认原文件哈希不变。项目模式测试目录授权、模板／记忆／技能、备份和原子写回；以外部编辑器修改原稿后确认应用拒绝覆盖。两种方式的 Picker／原生路径授权都须实测。
3. 用测试端点测试独立及带上下文的请求、错误恢复和安全存储重启恢复，不要用私有真实稿件做冒烟。切换配色和系统主题，重启后检查恢复。
4. 在 Markdown 中修改标题／本地图片并查看即时预览；阻止远程图片。打开并翻页、缩放本机 PDF；测试外部打开 DOCX、重新载入及关闭未保存草稿。
5. 实验包用 `examples/paper.tex` 和 `tex/writer-multipage.tex` 验证两次编译、页数、未保存修改、清理和失败状态。需要分别核验 x86_64 模拟器和 arm64 真机，不能用 Linux 编译结果代替鸿蒙运行结果。
