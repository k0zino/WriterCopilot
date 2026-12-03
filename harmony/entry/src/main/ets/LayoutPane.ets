import { common } from '@kit.AbilityKit';
import { webview } from '@kit.ArkWeb';
import { LengthMetrics } from '@kit.ArkUI';
import { BusinessError } from '@kit.BasicServicesKit';
import { fileIo } from '@kit.CoreFileKit';
import { PdfView, pdfService, pdfViewManager } from '@kit.PDFKit';
import { LatexPdf, Swatch } from 'libwriter_pc.so';
import { canPreviewMarkdown, canUsePdfKit } from './DeviceCapabilities';
import { chooseLocalPdf, viewPdf } from './Documents';

// A nonempty base URL gives ArkWeb an in-memory HTML body rather than a large data: URL.
// The Web component blocks network loads, and .invalid cannot resolve on the public internet.
const MARKDOWN_BASE: string = 'https://writer-layout.invalid/';
const PDF_LIMIT: number = 32 * 1024 * 1024;

enum PdfInput { Picker, Companion, Latex }

class PdfSnapshot {
  readonly directory: string;
  readonly path: string;

  constructor(directory: string) {
    this.directory = directory;
    this.path = `${directory}/preview.pdf`;
  }

  async remove(): Promise<void> {
    try {
      await fileIo.unlink(this.path);
    } catch (_) {
      // The file may not have been created yet.
    }
    try {
      await fileIo.rmdir(this.directory);
    } catch (_) {
      // Cache cleanup is best-effort when the process or filesystem is shutting down.
    }
  }
}

async function copyPdfToCache(inputPath: string, cacheDir: string): Promise<PdfSnapshot> {
  let snapshot: PdfSnapshot | undefined;
  try {
    const input = await fileIo.open(inputPath, fileIo.OpenMode.READ_ONLY | fileIo.OpenMode.NONBLOCK |
      fileIo.OpenMode.NOFOLLOW);
    try {
      const stat = await fileIo.stat(input.fd);
      if (!stat.isFile() || stat.size <= 0 || stat.size > PDF_LIMIT) {
        throw new Error('请选择 32 MiB 以内的非空 PDF 本机文件。');
      }
      const current = new PdfSnapshot(await fileIo.mkdtemp(`${cacheDir}/writer-pdf-XXXXXX`));
      snapshot = current;
      const output = await fileIo.open(current.path, fileIo.OpenMode.WRITE_ONLY | fileIo.OpenMode.CREATE);
      try {
        const buffer = new ArrayBuffer(128 * 1024);
        let total = 0;
        while (true) {
          const count = await fileIo.read(input.fd, buffer);
          if (count === 0) {
            break;
          }
          total += count;
          if (total > PDF_LIMIT || total > stat.size) {
            throw new Error('复制时 PDF 大小发生变化。请重新打开。');
          }
          let written = 0;
          while (written < count) {
            const bytes = written === 0 ? buffer : buffer.slice(written, count);
            const step = await fileIo.write(output.fd, bytes, { length: count - written });
            if (step <= 0) {
              throw new Error('无法完整复制 PDF。');
            }
            written += step;
          }
        }
        if (total !== stat.size) {
          throw new Error('复制时 PDF 大小发生变化。请重新打开。');
        }
      } finally {
        await fileIo.close(output);
      }
    } finally {
      await fileIo.close(input);
    }
    if (!snapshot) {
      throw new Error('无法创建 PDF 缓存副本。');
    }
    return snapshot;
  } catch (error) {
    await snapshot?.remove();
    throw new Error((error as BusinessError).message || '无法读取所选 PDF。');
  }
}

@Component
struct LayoutPdfPreview {
  @Prop @Watch('documentChanged') documentName: string = '';
  @Prop @Watch('documentChanged') companionPdf: string = '';
  @Prop busy: boolean = false;
  @Prop compileEnabled: boolean = false;
  compileDraft: () => Promise<LatexPdf | undefined> = async () => undefined;
  @State private supported: boolean = false;
  @State private loading: string = '';
  @State private error: string = '';
  @State private pages: number = 0;
  @State private page: number = 0;
  @State private zoom: number = 1;

  private controller?: pdfViewManager.PdfController;
  private snapshot?: PdfSnapshot;
  private generation: number = 0;

  aboutToAppear(): void {
    try {
      if (canUsePdfKit()) {
        this.controller = new pdfViewManager.PdfController();
        this.supported = true;
      }
    } catch (_) {
      // The SDK exposes PDF Kit for PC, but not every system image includes it.
    }
  }

  aboutToDisappear(): void {
    this.generation++;
    this.releasePdf();
  }

  private documentChanged(): void {
    this.generation++;
    this.releasePdf();
    this.error = '';
  }

  private releasePdf(): void {
    const snapshot = this.snapshot;
    this.snapshot = undefined;
    this.pages = 0;
    this.page = 0;
    this.zoom = 1;
    if (snapshot) {
      this.releaseKitDocument(this.controller);
      snapshot.remove();
    }
  }

  private releaseKitDocument(controller: pdfViewManager.PdfController | undefined): void {
    try {
      controller?.releaseDocument();
    } catch (_) {
      // A failed or detached viewer may already have released the document.
    }
  }

  private updateView(controller: pdfViewManager.PdfController): void {
    if (this.pages > 0) {
      this.page = controller.getPageIndex();
      this.zoom = controller.getPageZoom();
    }
  }

  private async openPdf(input: PdfInput): Promise<void> {
    const controller = this.controller;
    if (!controller || this.busy || this.loading) {
      return;
    }
    const generation = ++this.generation;
    this.loading = input === PdfInput.Latex ? '正在编译当前草稿…' : '正在读取 PDF…';
    this.error = '';
    let candidate: PdfSnapshot | undefined;
    let kitStarted = false;
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      if (input === PdfInput.Latex) {
        const result = await this.compileDraft();
        if (!result) {
          return;
        }
        try {
          if (generation !== this.generation) {
            return;
          }
          candidate = await copyPdfToCache(result.path, context.cacheDir);
        } finally {
          await result.release();
        }
      } else {
        let inputPath = this.companionPdf;
        if (input === PdfInput.Companion) {
          if (!inputPath.startsWith('/')) {
            throw new Error('同名 PDF 的本地路径无效。');
          }
        } else {
          const uri = await chooseLocalPdf(context);
          if (!uri || generation !== this.generation) {
            return;
          }
          inputPath = uri;
        }
        candidate = await copyPdfToCache(inputPath, context.cacheDir);
      }
      if (generation !== this.generation) {
        return;
      }
      this.releasePdf();
      kitStarted = true;
      // Never hand PDF links to the system browser or another app.
      controller.registerActionClickListener(() => {});
      controller.registerScrollListener(() => {
        try {
          this.updateView(controller);
        } catch (_) {
          // Scroll callbacks can arrive while the viewer is detaching.
        }
      });
      const result = await controller.loadDocument(candidate.path);
      if (generation !== this.generation) {
        return;
      }
      if (result === pdfService.ParseResult.PARSE_ERROR_PASSWORD) {
        this.error = '此 PDF 需要密码，暂不支持加密 PDF 预览。';
        return;
      }
      if (result !== pdfService.ParseResult.PARSE_SUCCESS || controller.getPageCount() <= 0) {
        this.error = '无法读取此 PDF（文件无效，或当前设备/模拟器不支持 PDF Kit）。';
        return;
      }
      controller.setPageFit(pdfService.PageFit.FIT_WIDTH);
      this.pages = controller.getPageCount();
      this.updateView(controller);
      this.snapshot = candidate;
      candidate = undefined;
    } catch (error) {
      if (generation === this.generation) {
        this.error = kitStarted ? 'PDF Kit 无法预览此文件。可尝试用外部应用打开。' :
          ((error as BusinessError).message || '无法读取所选 PDF。');
      }
    } finally {
      if (candidate) {
        if (kitStarted) {
          this.releaseKitDocument(controller);
          this.pages = 0;
        }
        await candidate.remove();
      }
      this.loading = '';
    }
  }

  private async openExternalPdf(): Promise<void> {
    if (this.busy || this.loading) {
      return;
    }
    const generation = ++this.generation;
    this.loading = '正在选择 PDF…';
    this.error = '';
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const uri = await chooseLocalPdf(context);
      if (uri && generation === this.generation) {
        await viewPdf(context, uri);
      }
    } catch (error) {
      if (generation === this.generation) {
        this.error = (error as BusinessError).message || '无法用外部应用打开 PDF。';
      }
    } finally {
      this.loading = '';
    }
  }

  private turnPage(offset: number): void {
    try {
      const next = Math.max(0, Math.min(this.pages - 1, this.page + offset));
      this.controller?.goToPage(next);
      this.page = next;
    } catch (_) {
      this.error = '无法切换 PDF 页码。';
    }
  }

  private changeZoom(factor: number): void {
    try {
      if (this.controller && this.pages > 0) {
        const zoom = Math.max(0.1, Math.min(4, this.zoom * factor));
        // PDF Kit gives fit mode precedence over manual zoom.
        if (this.controller.getPageFit() !== pdfService.PageFit.FIT_NONE) {
          this.controller.setPageFit(pdfService.PageFit.FIT_NONE);
        }
        this.controller.setPageZoom(zoom);
        this.updateView(this.controller);
      }
    } catch (_) {
      this.error = '无法调整 PDF 缩放。';
    }
  }

  build() {
    Column({ space: 6 }) {
      if (this.supported && this.controller) {
        Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center, space: { main: LengthMetrics.vp(6),
          cross: LengthMetrics.vp(4) } }) {
          if (this.compileEnabled) {
            Button('编译预览（实验）').enabled(!this.busy && !this.loading).onClick(() => { this.openPdf(PdfInput.Latex); })
          }
          Button('打开本机 PDF').enabled(!this.busy && !this.loading).onClick(() => { this.openPdf(PdfInput.Picker); })
          if (this.error.length > 0) {
            Button('外部打开 PDF').enabled(!this.busy && !this.loading).onClick(() => { this.openExternalPdf(); })
          }
          if (this.companionPdf.length > 0) {
            Button('打开同名 PDF').enabled(!this.busy && !this.loading).onClick(() => { this.openPdf(PdfInput.Companion); })
          }
          if (this.pages > 0) {
            Button('上一页').enabled(!this.loading && this.page > 0).onClick(() => { this.turnPage(-1); })
            Text(`${this.page + 1} / ${this.pages}`).fontSize(13)
            Button('下一页').enabled(!this.loading && this.page + 1 < this.pages)
              .onClick(() => { this.turnPage(1); })
            Button('缩小').enabled(!this.loading && this.zoom > 0.1).onClick(() => { this.changeZoom(0.8); })
            Text(`${Math.round(this.zoom * 100)}%`).fontSize(13)
            Button('放大').enabled(!this.loading && this.zoom < 4).onClick(() => { this.changeZoom(1.25); })
          }
        }.width('100%')
        if (this.loading || this.error.length > 0 || this.pages === 0) {
          Text(this.loading || this.error || '选择本机 PDF（最多 32 MiB）。')
            .fontSize(13).fontColor(this.error && !this.loading ? $r('app.color.warning') : $r('app.color.muted'))
            .maxLines(10).textOverflow({ overflow: TextOverflow.Ellipsis }).copyOption(CopyOptions.InApp)
        }
        PdfView({ controller: this.controller, pageLayout: pdfService.PageLayout.LAYOUT_SINGLE,
          isContinuous: false, showScroll: true, pageFit: pdfService.PageFit.FIT_WIDTH })
          .width('100%').layoutWeight(1)
      } else {
        Text(this.loading || this.error || '此设备未提供应用内 PDF 预览，可选择本机 PDF 交给外部应用。')
          .fontSize(13).fontColor(this.error ? $r('app.color.warning') : $r('app.color.muted'))
        Button('外部打开 PDF').enabled(!this.busy && !this.loading).onClick(() => { this.openExternalPdf(); })
      }
    }.width('100%').height('100%').alignItems(HorizontalAlign.Start)
  }
}

@Component
export struct LayoutPane {
  @Prop @Watch('markdownChanged') source: string = '';
  @Prop @Watch('formatChanged') format: string = '';
  @Prop @Watch('markdownChanged') name: string = '';
  @Prop busy: boolean = false;
  @Prop dirty: boolean = false;
  @Prop writesProject: boolean = false;
  @Prop companionPdf: string = '';
  @Prop @Watch('markdownChanged') swatch: Swatch | undefined = undefined;
  @Prop pdfLatex: boolean = false;
  compileLatex: (source: string) => Promise<LatexPdf | undefined> = async (_source: string) => undefined;
  onChangeSource: (text: string) => void = () => {};
  onSaveSource: () => void = () => {};
  onResetSource: () => void = () => {};
  onOpenExternal: (pdf: boolean) => void = (_pdf: boolean) => {};
  makeMarkdown: (source: string) => Promise<string> = async (_source: string) => '';

  @State private wide: boolean = true;
  @State private showPdf: boolean = false;
  @State private markdownError: string = '';
  @State private webAvailable: boolean = false;

  private web?: webview.WebviewController;
  private mounted: boolean = false;
  private webReady: boolean = false;
  private markdownTimer: number = -1;
  private markdownVersion: number = 0;
  private pendingMarkdown: boolean = false;
  private renderingMarkdown: boolean = false;

  aboutToAppear(): void {
    this.mounted = true;
    this.initWeb();
  }

  aboutToDisappear(): void {
    this.mounted = false;
    this.resetWeb();
  }

  private initWeb(): void {
    if (this.format !== 'Markdown' || !canPreviewMarkdown()) {
      return;
    }
    try {
      this.web = new webview.WebviewController();
      this.webAvailable = true;
    } catch (_) {
      // Allow source editing even if the device cannot initialize ArkWeb.
    }
  }

  private resetWeb(): void {
    this.webReady = false;
    this.webAvailable = false;
    this.web = undefined;
    this.markdownError = '';
    this.markdownVersion++;
    this.pendingMarkdown = false;
    if (this.markdownTimer !== -1) {
      clearTimeout(this.markdownTimer);
      this.markdownTimer = -1;
    }
  }

  private formatChanged(): void {
    this.resetWeb();
    this.showPdf = false;
    this.initWeb();
  }

  private selectPdf(showPdf: boolean): void {
    this.resetWeb();
    this.showPdf = showPdf;
    if (!showPdf) {
      this.initWeb();
    }
  }

  private markdownChanged(): void {
    this.markdownVersion++;
    this.pendingMarkdown = false;
    if (this.markdownTimer !== -1) {
      clearTimeout(this.markdownTimer);
      this.markdownTimer = -1;
    }
    if (!this.webReady || !this.mounted || this.showPdf || this.format !== 'Markdown') {
      return;
    }
    this.markdownTimer = setTimeout(() => {
      this.markdownTimer = -1;
      this.pendingMarkdown = true;
      this.renderMarkdown();
    }, 250);
  }

  private async renderMarkdown(): Promise<void> {
    const web = this.web;
    if (!web || this.renderingMarkdown || !this.pendingMarkdown || !this.webReady) {
      return;
    }
    const version = this.markdownVersion;
    this.pendingMarkdown = false;
    this.renderingMarkdown = true;
    try {
      const html = await this.makeMarkdown(this.source);
      if (version === this.markdownVersion && this.webReady) {
        web.loadData(html, 'text/html', 'UTF-8', MARKDOWN_BASE, 'about:blank');
        this.markdownError = '';
      }
    } catch (error) {
      if (version === this.markdownVersion && this.webReady) {
        this.markdownError = (error as BusinessError).message || '无法预览 Markdown。';
      }
    } finally {
      this.renderingMarkdown = false;
      if (this.pendingMarkdown) {
        this.renderMarkdown();
      }
    }
  }

  @Builder private sourceEditor() {
    Column({ space: 6 }) {
      Text(this.dirty ? '源文件 · 有未保存修改' : '源文件').fontSize(15).fontWeight(FontWeight.Medium)
        .fontColor(this.swatch?.ink ?? $r('app.color.ink'))
      TextArea({ text: this.source, placeholder: '输入文稿源代码' }).width('100%').layoutWeight(1)
        .fontFamily('monospace').fontSize(15).barState(BarState.Auto)
        .backgroundColor(this.swatch?.panel ?? $r('app.color.surface'))
        .fontColor(this.swatch?.ink ?? $r('app.color.ink'))
        .enabled(!this.busy).onChange((text: string) => {
          if (text !== this.source) {
            this.onChangeSource(text);
          }
        })
    }.alignItems(HorizontalAlign.Start).padding(10).borderRadius(8)
      .backgroundColor(this.swatch?.canvas ?? $r('app.color.paper')).flexGrow(1).flexShrink(1).flexBasis(0)
  }

  @Builder private preview() {
    Column({ space: 6 }) {
      if (this.format === 'Markdown') {
        Row({ space: 8 }) {
          Button('Markdown 预览').enabled(this.showPdf).onClick(() => { this.selectPdf(false); })
          Button('PDF').enabled(!this.showPdf).onClick(() => { this.selectPdf(true); })
        }
      } else if (this.format === 'LaTeX') {
        Text(this.pdfLatex ? 'pdfLaTeX 试验引擎：只编译可信文稿，草稿修改后需重新编译。' :
          '未加载 pdfLaTeX 试验引擎。可在外部生成 PDF，再打开预览。').fontSize(13)
          .fontColor(this.swatch?.muted ?? $r('app.color.muted'))
      } else {
        Text('DOCX 不支持源代码编辑。请使用外部应用排版，并可在此预览 PDF。')
          .fontSize(13).fontColor(this.swatch?.muted ?? $r('app.color.muted'))
      }
      if (this.format === 'Markdown' && !this.showPdf) {
        if (this.markdownError) {
          Text(`未更新预览：${this.markdownError}`).fontSize(13).fontColor($r('app.color.warning'))
        }
        if (this.webAvailable && this.web) {
          Web({ src: 'about:blank', controller: this.web }).width('100%').layoutWeight(1)
            .darkMode(this.swatch ? (this.swatch.dark ? WebDarkMode.On : WebDarkMode.Off) : WebDarkMode.Auto)
            .javaScriptAccess(false).fileAccess(false).domStorageAccess(false)
            .onlineImageAccess(false).blockNetwork(true)
            .onOverrideUrlLoading((request) => {
              const url = request.getRequestUrl();
              return url !== 'about:blank' && url !== MARKDOWN_BASE;
            })
            .onErrorReceive((event) => {
              if (event.request.isMainFrame() && event.request.getRequestUrl() !== 'about:blank') {
                this.markdownError = 'ArkWeb 无法加载生成的 Markdown 预览。';
              }
            })
            .onControllerAttached(() => {
              this.webReady = true;
              this.markdownChanged();
            })
        } else {
          Text('此设备无法初始化 Markdown 预览，仍可编辑和保存源文件。')
            .fontSize(13).fontColor(this.swatch?.muted ?? $r('app.color.muted'))
        }
      } else {
        Column() {
          LayoutPdfPreview({
            documentName: this.name, companionPdf: this.companionPdf, busy: this.busy,
            compileEnabled: this.format === 'LaTeX' && this.pdfLatex,
            compileDraft: () => this.compileLatex(this.source)
          })
        }.width('100%').layoutWeight(1)
      }
    }.alignItems(HorizontalAlign.Start).padding(10).borderRadius(8)
      .backgroundColor(this.swatch?.canvas ?? $r('app.color.paper')).flexGrow(1).flexShrink(1).flexBasis(0)
  }

  build() {
    Column({ space: 8 }) {
      Text(this.name).fontSize(17).fontWeight(FontWeight.Medium).maxLines(1)
        .fontColor(this.swatch?.ink ?? $r('app.color.ink'))
        .textOverflow({ overflow: TextOverflow.Ellipsis }).width('100%')
      Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center, space: { main: LengthMetrics.vp(8),
        cross: LengthMetrics.vp(4) } }) {
        if (this.format === 'Markdown' || this.format === 'LaTeX') {
          Button(this.writesProject ? '保存并写回' : '保存到副本').enabled(!this.busy && this.dirty)
            .onClick(() => { this.onSaveSource(); })
          Button('还原草稿').enabled(!this.busy && this.dirty).onClick(() => { this.onResetSource(); })
        }
        Button('外部打开原稿').enabled(!this.busy).onClick(() => { this.onOpenExternal(false); })
        if (this.companionPdf.length > 0) {
          Button('外部查看同名 PDF').enabled(!this.busy).onClick(() => { this.onOpenExternal(true); })
        }
      }.width('100%')
      Flex({ direction: this.wide ? FlexDirection.Row : FlexDirection.Column, alignItems: ItemAlign.Stretch,
        space: { main: LengthMetrics.vp(8) } }) {
        if (this.format === 'Markdown' || this.format === 'LaTeX') {
          this.sourceEditor()
        }
        this.preview()
      }.width('100%').layoutWeight(1)
    }.width('100%').height('100%').alignItems(HorizontalAlign.Start).padding(10)
      .onAreaChange((_, area: Area) => { this.wide = parseFloat(area.width.toString()) >= 740; })
  }
}
