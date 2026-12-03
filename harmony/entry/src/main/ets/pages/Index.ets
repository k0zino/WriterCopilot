import { common } from '@kit.AbilityKit';
import { LengthMetrics, window } from '@kit.ArkUI';
import { BusinessError } from '@kit.BasicServicesKit';
import {
  Appearance, BlockRow, BlockSpan, DiffSegment, Draft, LatexPdf, ModelInput, Passage, PreviewStyle, Review, Swatch,
  Workspace, choosePalette, loadAppearance, loadSample, pdfLatexAvailable, validateModel
} from 'libwriter_pc.so';
import {
  chooseProject, exportDocument, importPaletteFile, importProjectSkill, openCompanionPdf, openDocument, openExternal,
  reloadDocument
} from '../Documents';
import { forgetModelSettings, readModelSettings, rememberModelSettings } from '../ModelSettings';
import { LayoutPane } from '../LayoutPane';
import { ReadingPage, ReadingRow } from '../ReadingPage';
import { canUseAssetStore, localDeviceReport } from '../DeviceCapabilities';

enum Step { Read, Edit, Review }
enum Tools { None, Project, Model, Palette, Device }

function selectOptions(labels: string[]): SelectOption[] {
  return labels.map((label: string): SelectOption => ({ value: label }));
}

@Entry
@Component
struct Index {
  @State private wide: boolean = true;
  @State private tabletBuild: boolean = false;
  @State private busy: string = '';
  @State private error: string = '';
  @State private note: string = '';
  @State private name: string = '';
  @State private format: string = '';
  @State private total: number = 0;
  @State private rows: BlockRow[] = [];
  @State private pageStart: number = 0;
  @State private current: number = -1;
  @State private selected: string = '';
  @State private step: Step = Step.Read;
  @State private replacement: string = '';
  @State private before: DiffSegment[] = [];
  @State private after: DiffSegment[] = [];
  @State private copyDirty: boolean = false;
  @State private projectName: string = '';
  @State private files: string[] = [];
  @State private relative: string = '';
  @State private layout: boolean = false;
  @State private layoutKey: number = 0;
  @State private hideOutline: boolean = false;
  @State private layoutSource: string = '';
  @State private layoutBase: string = '';
  @State private companionPdf: string = '';
  @State private pdfLatex: boolean = false;
  @State private tools: Tools = Tools.None;
  @State private memoryDraft: string = '';
  @State private memoryBase: string = '';
  @State private templateName: string = '';
  @State private templates: string[] = ['不使用'];
  @State private skills: string[] = ['不使用'];
  @State private templateIndex: number = 0;
  @State private skillIndex: number = 0;
  @State private isolated: boolean = true;
  @State private prompt: string = '';
  @State private endpointInput: string = '';
  @State private modelInput: string = '';
  @State private keyInput: string = '';
  @State private activeModel: string = '';
  @State private swatches: Swatch[] = [];
  @State private chosen: string = 'system';
  @State private palette: Swatch | undefined = undefined;

  private draft?: Draft;
  private workspace?: Workspace;
  private passage?: Passage;
  private review?: Review;
  private modelConfig?: ModelInput;
  private uri: string = '';
  private rangeStart: number = 0;
  private rangeEnd: number = 0;
  private outlineScroll: Scroller = new Scroller();
  private readerScroll: Scroller = new Scroller();
  private editScroll: Scroller = new Scroller();
  private readingPage: ReadingPage = new ReadingPage();
  private mainWindow?: window.Window;
  private visible: boolean = false;

  aboutToAppear(): void {
    this.visible = true;
    this.tabletBuild = this.host().abilityInfo.bundleName.endsWith('.tabletpreview');
    this.bindCloseGuard();
    this.loadSettings();
  }

  aboutToDisappear(): void {
    this.visible = false;
    try {
      this.mainWindow?.off('windowWillClose', this.guardClose);
    } catch (_) {
      // The window can already have been destroyed.
    }
    this.mainWindow = undefined;
  }

  private host(): common.UIAbilityContext {
    return this.getUIContext().getHostContext() as common.UIAbilityContext;
  }

  private configDir(): string {
    return `${this.host().filesDir}/writer-config`;
  }

  private async action(status: string, work: () => Promise<void>): Promise<void> {
    if (this.busy) {
      return;
    }
    this.busy = status;
    this.error = '';
    try {
      await work();
    } catch (error) {
      this.error = (error as BusinessError).message || '操作未完成。';
    } finally {
      this.busy = '';
    }
  }

  private async bindCloseGuard(): Promise<void> {
    try {
      const main = await window.getLastWindow(this.host());
      if (this.visible) {
        main.on('windowWillClose', this.guardClose);
        this.mainWindow = main;
      }
    } catch (_) {
      // The app still warns about pending work when replacing a document.
    }
  }

  private guardClose = async (): Promise<boolean> => {
    if (this.busy) {
      return true;
    }
    if (!this.pending()) {
      return false;
    }
    this.busy = '等待确认…';
    try {
      return !(await this.confirmDiscard('放弃并关闭'));
    } finally {
      this.busy = '';
    }
  };

  private pending(includeMemory: boolean = true): boolean {
    return this.copyDirty || this.step !== Step.Read || this.layoutSource !== this.layoutBase ||
      (includeMemory && this.memoryDraft !== this.memoryBase);
  }

  private async confirmDiscard(label: string): Promise<boolean> {
    try {
      const choice = await this.getUIContext().getPromptAction().showDialog({
        title: '放弃未保存的改动？',
        message: '排版草稿、未接受的建议和未保存的修改不会写入磁盘。',
        buttons: [{ text: '继续编辑', color: '#854920' }, { text: label, color: '#A63D33' }]
      });
      return choice.index === 1;
    } catch (_) {
      return false;
    }
  }

  private resetEdit(): void {
    this.step = Step.Read;
    this.passage = undefined;
    this.review = undefined;
    this.replacement = '';
    this.before = [];
    this.after = [];
  }

  private setProject(workspace?: Workspace, files: string[] = []): void {
    this.workspace = workspace;
    this.projectName = workspace?.name ?? '';
    this.files = files;
    this.tools = Tools.None;
    this.memoryDraft = '';
    this.memoryBase = '';
    this.templates = ['不使用'];
    this.skills = ['不使用'];
    this.templateIndex = 0;
    this.skillIndex = 0;
    this.isolated = true;
    this.prompt = '';
    this.templateName = '';
  }

  private installDraft(draft?: Draft, relative: string = '', uri: string = ''): void {
    this.relative = relative;
    this.uri = uri;
    this.copyDirty = false;
    this.layoutKey++;
    this.setDraft(draft, 0);
    this.note = this.workspace ? '项目模式：接受建议或保存排版时检查原稿并备份。' :
      '单文件模式：原稿只读，接受或保存的修改可以导出副本。';
  }

  private setDraft(draft: Draft | undefined, focus: number): void {
    this.resetEdit();
    this.draft = draft;
    this.name = draft?.name ?? '';
    this.format = draft?.format ?? '';
    this.total = draft?.blockCount ?? 0;
    this.layoutBase = draft?.source ?? '';
    this.layoutSource = this.layoutBase;
    this.companionPdf = draft?.companionPdf ?? '';
    this.pageStart = this.total ? Math.floor(Math.min(focus, this.total - 1) / 80) * 80 : 0;
    this.resetPage(this.total ? Math.min(focus, this.total - 1) : -1);
  }

  private resetPage(index: number): void {
    this.rows = this.draft?.rows(this.pageStart) ?? [];
    this.readingPage.reset(this.draft, this.pageStart, this.rows.length);
    this.focus(index, false);
    if (index >= 0) {
      this.readerScroll.scrollToIndex(index - this.pageStart, false, ScrollAlign.START);
      this.outlineScroll.scrollToIndex(index - this.pageStart, false, ScrollAlign.START);
    }
  }

  private focus(index: number, scroll: boolean = true): void {
    if (this.step !== Step.Read) {
      return;
    }
    this.current = index;
    this.rangeStart = 0;
    this.rangeEnd = 0;
    this.selected = '';
    if (scroll) {
      this.readerScroll.scrollToIndex(index - this.pageStart, false, ScrollAlign.START);
    }
  }

  private selectRange(row: ReadingRow, start: number, end: number): void {
    if (this.busy || this.step !== Step.Read || !this.readingPage.owns(row) ||
      start < 0 || end <= start || end > row.block.text.length) {
      return;
    }
    this.current = row.index;
    this.rangeStart = start;
    this.rangeEnd = end;
    this.selected = row.block.text.slice(start, end);
  }

  private changePage(start: number): void {
    if (!this.draft || this.busy || this.step !== Step.Read || start < 0 || start >= this.total) {
      return;
    }
    this.pageStart = start;
    this.resetPage(start);
  }

  private async open(sample: boolean): Promise<void> {
    await this.action('正在打开…', async () => {
      if (this.pending() && !(await this.confirmDiscard('放弃并打开'))) {
        return;
      }
      if (sample) {
        const draft = loadSample();
        this.setProject();
        this.installDraft(draft);
      } else {
        const opened = await openDocument(this.host());
        if (opened) {
          this.setProject();
          this.installDraft(opened.draft, '', opened.uri);
        }
      }
    });
  }

  private async openProject(): Promise<void> {
    await this.action('正在选择项目…', async () => {
      if (this.pending() && !(await this.confirmDiscard('放弃并打开'))) {
        return;
      }
      const workspace = await chooseProject(this.host());
      if (!workspace) {
        return;
      }
      const files = await workspace.documents();
      this.setProject(workspace, files);
      this.installDraft();
      if (files.length) {
        this.installDraft(await workspace.load(files[0]), files[0]);
      }
      await this.refreshBanks(workspace);
    });
  }

  private async selectDocument(relative: string): Promise<void> {
    const workspace = this.workspace;
    if (!workspace || relative === this.relative) {
      return;
    }
    await this.action('正在打开文稿…', async () => {
      if (this.pending(false) && !(await this.confirmDiscard('放弃并打开'))) {
        return;
      }
      this.installDraft(await workspace.load(relative), relative);
    });
  }

  private async refreshFiles(): Promise<void> {
    const workspace = this.workspace;
    if (workspace) {
      await this.action('正在扫描项目…', async () => { this.files = await workspace.documents(); });
    }
  }

  private async reload(): Promise<void> {
    if (!this.draft) {
      return;
    }
    await this.action('正在重新载入…', async () => {
      if (this.pending(false) && !(await this.confirmDiscard('放弃并载入'))) {
        return;
      }
      const draft = this.workspace ? await this.workspace.load(this.relative) :
        (this.uri ? await reloadDocument(this.uri) : loadSample());
      this.installDraft(draft, this.relative, this.uri);
    });
  }

  private startEdit(useRange: boolean): void {
    if (!this.draft || this.current < 0 || this.busy || this.step !== Step.Read) {
      return;
    }
    if (this.layoutSource !== this.layoutBase) {
      this.error = '请先保存或撤销排版草稿，再改正文。';
      return;
    }
    this.error = '';
    try {
      this.passage = useRange ? this.draft.select(this.current, this.rangeStart, this.rangeEnd) :
        this.draft.select(this.current);
      this.replacement = this.passage.encoded;
      this.step = Step.Edit;
      this.editScroll.scrollEdge(Edge.Top);
    } catch (error) {
      this.error = (error as BusinessError).message;
    }
  }

  private async prepareReview(useModel: boolean): Promise<void> {
    const passage = this.passage;
    const model = this.modelConfig;
    if (!passage || this.step !== Step.Edit) {
      return;
    }
    await this.action(useModel ? '正在请求模型…' : '正在检查修改…', async () => {
      if (useModel && !model) {
        throw new Error('请先设置模型端点和模型名。');
      }
      const review = useModel && model ? await passage.suggest(model, {
        prompt: this.prompt,
        isolated: this.isolated,
        template: this.templateIndex > 0 ? this.templates[this.templateIndex] : '',
        skill: this.skillIndex > 0 ? this.skills[this.skillIndex] : ''
      }) : await passage.review(this.replacement);
      this.review = review;
      this.replacement = review.replacement;
      this.before = review.before;
      this.after = review.after;
      this.step = Step.Review;
      this.editScroll.scrollEdge(Edge.Top);
    });
  }

  private async accept(): Promise<void> {
    const review = this.review;
    if (!review || this.step !== Step.Review) {
      return;
    }
    await this.action('正在接受建议…', async () => {
      const draft = await review.accept();
      this.copyDirty = this.workspace === undefined;
      this.setDraft(draft, this.current);
      this.note = this.copyDirty ? '已接受到内存副本；请导出后再关闭。' : '修改已写回 · 原稿已备份';
    });
  }

  private async saveLayout(): Promise<void> {
    const draft = this.draft;
    if (!draft || this.layoutSource === this.layoutBase || this.step !== Step.Read) {
      return;
    }
    await this.action('正在保存排版…', async () => {
      const updated = await draft.saveSource(this.layoutSource);
      this.copyDirty = this.workspace === undefined;
      this.setDraft(updated, Math.max(0, this.current));
      this.note = this.copyDirty ? '排版已更新到内存副本；请导出。' : '排版已写回 · 原稿已备份';
    });
  }

  private async exportCopy(): Promise<void> {
    const draft = this.draft;
    if (!draft || this.step !== Step.Read || this.layoutSource !== this.layoutBase) {
      return;
    }
    await this.action('正在导出…', async () => {
      const name = await exportDocument(this.host(), draft);
      if (name !== undefined) {
        this.copyDirty = false;
        this.note = `已导出「${name}」。`;
      }
    });
  }

  private saveShortcut(): void {
    if (this.tools !== Tools.None || this.busy || this.step !== Step.Read) {
      return;
    }
    if (this.layoutSource !== this.layoutBase) {
      if (this.layout) {
        this.saveLayout();
      } else {
        this.error = '请到排版页保存当前草稿。';
      }
    } else if (this.copyDirty || !this.workspace) {
      this.exportCopy();
    }
  }

  private async compileLatex(source: string): Promise<LatexPdf | undefined> {
    const draft = this.draft;
    if (!draft || this.busy || !this.pdfLatex || !this.layout || this.step !== Step.Read) {
      return undefined;
    }
    this.busy = '等待编译确认…';
    this.error = '';
    try {
      const choice = await this.getUIContext().getPromptAction().showDialog({
        title: '只编译你信任的 LaTeX 文稿',
        message: '试验引擎在临时目录工作，禁用 shell escape，但不是安全沙箱。请确认当前草稿与项目资源来源可信。',
        buttons: [{ text: '取消', color: '#854920' }, { text: '编译预览', color: '#854920' }]
      });
      if (choice.index !== 1) {
        return undefined;
      }
      this.busy = '正在编译 LaTeX 草稿…';
      const context = this.host();
      return await draft.compilePdfLatex(source, context.resourceDir, context.cacheDir);
    } finally {
      this.busy = '';
    }
  }

  private async showExternal(pdf: boolean = false): Promise<void> {
    const draft = this.draft;
    if (draft) {
      await this.action('正在打开外部应用…', async () => {
        if (pdf) {
          await openCompanionPdf(this.host(), this.companionPdf);
        } else {
          await openExternal(this.host(), draft, this.uri);
        }
      });
    }
  }

  private async refreshBanks(workspace: Workspace, template: string = '', skill: string = ''): Promise<void> {
    const banks = await workspace.banks();
    this.templates = ['不使用'].concat(banks.templates);
    this.skills = ['不使用'].concat(banks.skills);
    this.templateIndex = template ? Math.max(0, banks.templates.indexOf(template) + 1) : 0;
    this.skillIndex = skill ? Math.max(0, banks.skills.indexOf(skill) + 1) : 0;
  }

  private async showProjectTools(): Promise<void> {
    const workspace = this.workspace;
    if (!workspace || this.busy) {
      return;
    }
    if (this.tools === Tools.Project) {
      this.tools = Tools.None;
      return;
    }
    await this.action('正在读取项目状态…', async () => {
      if (this.memoryDraft === this.memoryBase) {
        this.memoryBase = await workspace.memory();
        this.memoryDraft = this.memoryBase;
      }
      this.tools = Tools.Project;
    });
  }

  private async saveMemory(): Promise<void> {
    const workspace = this.workspace;
    if (workspace) {
      await this.action('正在保存项目记忆…', async () => {
        await workspace.saveMemory(this.memoryDraft);
        this.memoryBase = this.memoryDraft;
        this.note = '项目记忆已保存，独立润色仍不发送它。';
      });
    }
  }

  private async saveTemplate(): Promise<void> {
    const workspace = this.workspace;
    if (workspace) {
      await this.action('正在保存模板…', async () => {
        const label = this.templateName.trim();
        await workspace.saveTemplate(label, this.prompt);
        await this.refreshBanks(workspace, label, this.skillIndex > 0 ? this.skills[this.skillIndex] : '');
        this.templateName = '';
        this.note = `已保存模板「${label}」。`;
      });
    }
  }

  private async importSkill(): Promise<void> {
    const workspace = this.workspace;
    if (workspace) {
      await this.action('正在导入写作技能…', async () => {
        const name = await importProjectSkill(this.host(), workspace);
        if (name !== undefined) {
          await this.refreshBanks(workspace, this.templateIndex > 0 ? this.templates[this.templateIndex] : '', name);
          this.note = `已导入「${name}」的提示文本；不会执行技能中的脚本。`;
        }
      });
    }
  }

  private useModel(settings?: ModelInput): void {
    this.modelConfig = settings;
    this.endpointInput = settings?.endpoint ?? '';
    this.modelInput = settings?.model ?? '';
    this.activeModel = settings ? `${settings.model} · ${settings.endpoint}` : '';
    this.keyInput = '';
  }

  private async loadSettings(): Promise<void> {
    await this.action('正在读取本机设置…', async () => {
      this.pdfLatex = pdfLatexAvailable(this.host().resourceDir);
      this.updateAppearance(await loadAppearance(this.configDir()));
      this.useModel(await readModelSettings());
    });
  }

  private async saveModel(remember: boolean): Promise<void> {
    await this.action('正在更新模型设置…', async () => {
      const settings: ModelInput = {
        endpoint: this.endpointInput.trim(), model: this.modelInput.trim(), key: this.keyInput.trim()
      };
      validateModel(settings);
      if (remember) {
        await rememberModelSettings(settings);
      }
      this.useModel(settings);
      this.note = remember ? '模型设置已安全保存；不会自动发送文稿。' : '模型设置仅在本次会话使用。';
      this.tools = Tools.None;
    });
  }

  private async clearModel(): Promise<void> {
    await this.action('正在清除模型设置…', async () => {
      await forgetModelSettings();
      this.useModel();
      this.note = '已清除模型设置。';
    });
  }

  private updateAppearance(state: Appearance): void {
    this.chosen = state.chosen;
    this.swatches = state.swatches;
    this.palette = state.chosen === 'system' ? undefined : state.swatches.find((p: Swatch) => p.id === state.chosen);
  }

  private async setPalette(id: string): Promise<void> {
    await this.action('正在应用配色…', async () => {
      this.updateAppearance(await choosePalette(this.configDir(), id));
    });
  }

  private async importPalette(): Promise<void> {
    await this.action('正在导入配色…', async () => {
      const state = await importPaletteFile(this.host(), this.configDir());
      if (state) {
        this.updateAppearance(state);
      }
    });
  }

  private ink(): ResourceColor { return this.palette?.ink ?? $r('app.color.ink'); }
  private muted(): ResourceColor { return this.palette?.muted ?? $r('app.color.muted'); }
  private surface(): ResourceColor { return this.palette?.panel ?? $r('app.color.surface'); }
  private paper(): ResourceColor { return this.palette?.canvas ?? $r('app.color.paper'); }
  private accent(): ResourceColor { return this.palette?.accent ?? $r('app.color.accent'); }
  private selectedColor(): ResourceColor { return this.palette?.panel ?? $r('app.color.selected'); }

  private theme(): CustomTheme | undefined {
    const p = this.palette;
    if (!p) {
      return undefined;
    }
    return { colors: {
      brand: p.accent, fontPrimary: p.ink, fontSecondary: p.muted, fontOnPrimary: p.accentInk,
      backgroundPrimary: p.canvas, backgroundSecondary: p.panel, compBackgroundEmphasize: p.accent,
      interactiveSelect: p.accent
    } };
  }

  private toggleTools(tool: Tools): void {
    if (!this.busy) {
      if (this.tools === Tools.Model) {
        this.keyInput = '';
      }
      this.tools = this.tools === tool ? Tools.None : tool;
    }
  }

  @Builder private workbenchToolbar() {
    Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center,
      space: { main: LengthMetrics.vp(6), cross: LengthMetrics.vp(6) } }) {
      Column({ space: 2 }) {
        Text('Writer Copilot').fontSize(23).fontWeight(FontWeight.Bold).fontColor(this.ink())
        Text(this.tabletBuild ? '鸿蒙平板 · 调试版' : '鸿蒙 PC · 文稿工作台').fontSize(12).fontColor(this.muted())
      }.alignItems(HorizontalAlign.Start).margin({ right: 10 })
      Button('打开项目').enabled(!this.busy).onClick(() => { this.openProject(); })
        .keyboardShortcut('O', [ModifierKey.CTRL, ModifierKey.SHIFT], () => { this.openProject(); })
      Button('打开文稿').enabled(!this.busy).onClick(() => { this.open(false); })
        .keyboardShortcut('O', [ModifierKey.CTRL], () => { this.open(false); })
      Button('重新载入').enabled(!this.busy && this.name.length > 0).onClick(() => { this.reload(); })
        .keyboardShortcut('R', [ModifierKey.CTRL], () => { this.reload(); })
      Button('导出副本').enabled(!this.busy && this.name.length > 0 && this.step === Step.Read &&
        this.layoutSource === this.layoutBase).onClick(() => { this.exportCopy(); })
      Button('项目记忆与模板').enabled(!this.busy && this.projectName.length > 0)
        .onClick(() => { this.showProjectTools(); })
        .keyboardShortcut('M', [ModifierKey.CTRL], () => { this.showProjectTools(); })
      Button('模型').enabled(!this.busy).onClick(() => { this.toggleTools(Tools.Model); })
      Button('配色').enabled(!this.busy).onClick(() => { this.toggleTools(Tools.Palette); })
        .keyboardShortcut('T', [ModifierKey.CTRL, ModifierKey.SHIFT], () => { this.toggleTools(Tools.Palette); })
      Button('设备自检').enabled(!this.busy).onClick(() => { this.toggleTools(Tools.Device); })
    }.width('100%').padding({ top: 8, bottom: 8, left: 16, right: 16 }).backgroundColor(this.paper())
  }

  @Builder private documentBar() {
    Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center, justifyContent: FlexAlign.SpaceBetween }) {
      Row({ space: 6 }) {
        Button(this.layout ? '内容' : '● 内容').enabled(!this.busy).onClick(() => { this.layout = false; })
        Button(this.layout ? '● 排版' : '排版').enabled(!this.busy && this.step === Step.Read)
          .onClick(() => { this.layout = true; })
        Button(this.hideOutline ? '显示段落' : '隐藏段落').enabled(!this.layout)
          .onClick(() => { this.hideOutline = !this.hideOutline; })
          .keyboardShortcut('B', [ModifierKey.CTRL, ModifierKey.SHIFT], () => { this.hideOutline = !this.hideOutline; })
      }.margin({ top: 4, bottom: 4 })
      if (this.projectName.length) {
        Row({ space: 6 }) {
          Text(this.projectName).fontSize(12).fontColor(this.muted()).maxLines(1)
            .textOverflow({ overflow: TextOverflow.Ellipsis }).constraintSize({ maxWidth: this.wide ? 120 : 84 })
          Select(selectOptions(this.files)).width(this.wide ? 200 : 140)
            .value(this.relative || '选择项目文稿').selected(this.files.indexOf(this.relative))
            .enabled(!this.busy && this.files.length > 0).onSelect((i: number) => { this.selectDocument(this.files[i]); })
          Button('刷新').enabled(!this.busy).onClick(() => { this.refreshFiles(); })
        }.margin({ top: 4, bottom: 4 })
      }
    }.width('100%').padding({ left: 14, right: 14 }).backgroundColor(this.paper())
  }

  @Builder private toolsTitle(label: string) {
    Row() {
      Text(label).fontSize(23).fontWeight(FontWeight.Medium).fontColor(this.ink()).layoutWeight(1)
      Button('返回文稿').enabled(!this.busy).onClick(() => {
        this.tools = Tools.None;
        this.keyInput = '';
      })
    }.width('100%')
  }

  @Builder private projectTools() {
    this.toolsTitle(`项目 · ${this.projectName}`)
    Text('项目记忆').fontSize(17).fontWeight(FontWeight.Medium).fontColor(this.ink())
    Text('记忆只随项目保存。关闭独立润色才会将记忆和相邻段落发给模型。').fontSize(13).fontColor(this.muted())
    TextArea({ text: this.memoryDraft, placeholder: '记录术语、读者与文风…' }).width('100%').height(170)
      .maxLength(48_000).enabled(!this.busy).onChange((value: string) => { this.memoryDraft = value; })
    Button('保存记忆').enabled(!this.busy && this.memoryDraft !== this.memoryBase).onClick(() => { this.saveMemory(); })
    Text('把本次提示存为模板').fontSize(17).fontWeight(FontWeight.Medium).fontColor(this.ink())
    TextArea({ text: this.prompt, placeholder: '本次提示，空白时使用默认润色指令' }).width('100%').height(96)
      .maxLength(48_000).enabled(!this.busy).onChange((value: string) => { this.prompt = value; })
    Row({ space: 8 }) {
      TextInput({ text: this.templateName, placeholder: '模板名称' }).layoutWeight(1).maxLength(120)
        .enabled(!this.busy).onChange((value: string) => { this.templateName = value; })
      Button('保存模板').enabled(!this.busy && this.templateName.trim().length > 0 && this.prompt.trim().length > 0)
        .onClick(() => { this.saveTemplate(); })
    }.width('100%')
    Row({ space: 8 }) {
      Button('导入 SKILL.md…').enabled(!this.busy).onClick(() => { this.importSkill(); })
      Text(`${this.templates.length - 1} 个模板 · ${this.skills.length - 1} 个技能`).fontColor(this.muted())
    }
  }

  @Builder private modelTools() {
    this.toolsTitle('模型连接')
    Text('支持 OpenAI 兼容 Chat Completions。远程用 HTTPS，本机可用 HTTP。仅点击「生成建议」时请求。')
      .fontSize(14).fontColor(this.muted())
    Text(this.activeModel ? `正在使用：${this.activeModel}` : '没有已启用的模型；仍可手动改稿。')
      .fontSize(14).fontColor(this.accent())
    TextInput({ text: this.endpointInput, placeholder: '端点，例如 https://服务地址/v1' }).width('100%')
      .maxLength(2048).enabled(!this.busy).onChange((value: string) => { this.endpointInput = value; })
    TextInput({ text: this.modelInput, placeholder: '模型名' }).width('100%').maxLength(256).enabled(!this.busy)
      .onChange((value: string) => { this.modelInput = value; })
    TextInput({ text: this.keyInput, placeholder: '密钥（可留空）' }).type(InputType.Password).width('100%')
      .maxLength(8192).enabled(!this.busy).onChange((value: string) => { this.keyInput = value; })
    Text(canUseAssetStore() ?
      '修改模型配置时需重新输入密钥；留空即不使用。安全保存使用系统 Asset Store，不写入文稿。' :
      '此设备未提供 Asset Store。模型配置只能在本次会话使用。')
      .fontSize(13).fontColor(this.muted())
    Row({ space: 8 }) {
      Button('本次使用').enabled(!this.busy).onClick(() => { this.saveModel(false); })
      Button('安全保存').enabled(!this.busy && canUseAssetStore()).onClick(() => { this.saveModel(true); })
      Button('清除设置').enabled(!this.busy).onClick(() => { this.clearModel(); })
    }
  }

  @Builder private paletteTools() {
    this.toolsTitle('配色方案')
    Text('配色只影响应用窗口，导入时只读取已校验的颜色。').fontSize(13).fontColor(this.muted())
    Button('导入 Ptyxis .palette…').enabled(!this.busy).onClick(() => { this.importPalette(); })
    ForEach(this.swatches, (item: Swatch) => {
      Button({ type: ButtonType.Normal }) {
        Row({ space: 8 }) {
          Text((this.chosen === item.id ? '✓  ' : '') + item.name).fontColor(item.ink).layoutWeight(1)
          Text('原文').padding(5).backgroundColor(item.before).fontColor(item.ink)
          Text('修改').padding(5).backgroundColor(item.after).fontColor(item.ink)
          Text('Aa').padding(5).backgroundColor(item.accent).fontColor(item.accentInk)
        }.padding(10).width('100%')
      }.width('100%').borderRadius(7).backgroundColor(item.canvas).border({ width: 1, color: item.border })
        .enabled(!this.busy).onClick(() => { this.setPalette(item.id); })
    }, (item: Swatch) => item.id)
  }

  @Builder private deviceTools() {
    this.toolsTitle('设备自检')
    Text(localDeviceReport(this.tabletBuild, this.pdfLatex)).fontSize(15).lineHeight(24)
      .fontColor(this.ink()).copyOption(CopyOptions.LocalDevice).width('100%')
    Text(`当前工作台布局：${this.wide ? '宽窗' : '窄窗'}。请在普通模式和电脑模式分别试用。`)
      .fontSize(13).fontColor(this.muted())
    Text('能力声明不是测试结果。目录读写、导出和 PDF 仍需分别打开文件验证。自检不会联网，也不读取设备序列号、稿件或密钥。')
      .fontSize(13).fontColor(this.muted())
  }

  @Builder private toolsPane() {
    Scroll() {
      Column({ space: 12 }) {
        if (this.tools === Tools.Project) {
          this.projectTools()
        } else if (this.tools === Tools.Model) {
          this.modelTools()
        } else if (this.tools === Tools.Palette) {
          this.paletteTools()
        } else if (this.tools === Tools.Device) {
          this.deviceTools()
        }
      }.width('100%').constraintSize({ maxWidth: 780 }).padding(20).alignItems(HorizontalAlign.Start)
    }.width('100%').layoutWeight(1).align(Alignment.Top)
  }

  @Builder private documentOutline() {
    Column({ space: 8 }) {
      Text(this.name).fontSize(16).fontWeight(FontWeight.Medium).fontColor(this.ink())
        .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis }).width('100%')
      Text(`${this.format} · ${this.total} 个段落 · ${this.projectName ? '项目写回' : '只读导入'}`)
        .fontSize(12).fontColor(this.muted()).width('100%')
      List({ scroller: this.outlineScroll, space: 3 }) {
        ForEach(this.rows, (row: BlockRow) => {
          ListItem() {
            Button({ type: ButtonType.Normal }) {
              Column({ space: 3 }) {
                Text(`${row.index + 1}   ${row.label}`).fontSize(12).fontColor(this.muted())
                Text(row.preview).fontSize(14).fontColor(this.ink())
                  .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
              }.width('100%').alignItems(HorizontalAlign.Start).padding(8)
            }.width('100%').borderRadius(6).backgroundColor(row.index === this.current ? this.selectedColor() : this.paper())
              .enabled(!this.busy && this.step === Step.Read).onClick(() => { this.focus(row.index); })
          }
        }, (row: BlockRow) => `${row.index}:${row.preview}`)
      }.width('100%').layoutWeight(1).scrollBar(BarState.Auto)
      if (this.total > this.rows.length) {
        this.pageButtons()
      }
    }.width(this.wide ? 265 : '100%').height(this.wide ? '100%' : 187).flexShrink(0)
      .padding(12).backgroundColor(this.paper()).borderRadius(10)
  }

  @Builder private pageButtons() {
    Row({ space: 6 }) {
      Button('上一组').enabled(!this.busy && this.step === Step.Read && this.pageStart > 0)
        .onClick(() => { this.changePage(Math.max(0, this.pageStart - 80)); })
      Button('下一组').enabled(!this.busy && this.step === Step.Read && this.pageStart + this.rows.length < this.total)
        .onClick(() => { this.changePage(this.pageStart + this.rows.length); })
    }
  }

  @Builder private readingBlock(row: ReadingRow) {
    Column({ space: 4 }) {
      if (row.block.marker.length > 0) {
        Text(row.block.marker).fontSize(13).fontWeight(FontWeight.Medium).fontColor(this.muted())
      }
      Text(row.block.spans.length ? undefined : row.block.text) {
        ForEach(row.block.spans, (run: BlockSpan) => {
          Span(run.text).fontColor(run.fixed ? this.muted() : this.ink())
            .fontWeight(run.face === 'bold' || row.block.heading > 0 ? FontWeight.Bold : FontWeight.Normal)
            .fontStyle(run.face === 'italic' || row.block.opaque ? FontStyle.Italic : FontStyle.Normal)
            .fontFamily(run.face === 'mono' ? 'monospace' : 'sans-serif')
        }, (_run: BlockSpan, index: number) => index.toString())
      }.fontSize(row.block.heading > 0 ? Math.max(18, 30 - 2 * row.block.heading) : 17)
        .lineSpacing(LengthMetrics.vp(8)).fontColor(this.ink()).width('100%').copyOption(CopyOptions.InApp)
        .caretColor(this.accent()).selectedBackgroundColor(this.accent())
        .onTextSelectionChange((start: number, end: number) => { this.selectRange(row, start, end); })
      if (row.block.clipped) {
        Text('段落过长，仅显示开头。请修改可见范围内的句子。').fontSize(13).fontColor(this.muted())
      }
    }.width('100%').padding(11).alignItems(HorizontalAlign.Start).borderRadius(6)
      .backgroundColor(row.index === this.current ? this.selectedColor() : this.paper())
      .onClick(() => {
        if (!this.busy && this.readingPage.owns(row) && row.index !== this.current) {
          this.focus(row.index, false);
        }
      })
  }

  @Builder private readPassage() {
    if (this.current < 0) {
      Text('文稿中没有可显示的段落。可到排版页查看原稿。').padding(12).fontColor(this.muted())
    } else {
      Column({ space: 8 }) {
        Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center, space: { main: LengthMetrics.vp(6),
          cross: LengthMetrics.vp(4) } }) {
          Text(`段落 ${this.current + 1} / ${this.total}`).fontSize(13).fontColor(this.muted())
          Button('修改所选').enabled(!this.busy && this.selected.length > 0).onClick(() => { this.startEdit(true); })
          Button('修改整段').enabled(!this.busy).onClick(() => { this.startEdit(false); })
          if (this.hideOutline && this.total > this.rows.length) {
            this.pageButtons()
          }
        }.width('100%')
        Text(this.selected ? `最近圈选：${this.selected}` : '点击段落，长按文字或拖动鼠标圈选。')
          .fontSize(13).fontColor(this.selected ? this.accent() : this.muted())
          .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis }).width('100%')
        List({ scroller: this.readerScroll, space: 6, initialIndex: Math.max(0, this.current - this.pageStart) }) {
          LazyForEach(this.readingPage, (row: ReadingRow) => {
            ListItem() {
              this.readingBlock(row)
            }
          }, (row: ReadingRow) => row.key)
        }.width('100%').layoutWeight(1).cachedCount(2).scrollBar(BarState.Auto)
      }.width('100%').height('100%').constraintSize({ maxWidth: 850 }).padding(12)
    }
  }

  @Builder private editPassage() {
    Text('编辑选区').fontSize(20).fontWeight(FontWeight.Medium).fontColor(this.ink())
    Text('手动修改时不换行，并原样保留 ⟦数字⟧ 标记。').fontSize(13).fontColor(this.muted())
    TextArea({ text: this.replacement }).height(146).width('100%').maxLength(36_000)
      .fontSize(17).fontColor(this.ink()).backgroundColor(this.surface())
      .enabled(!this.busy).onChange((text: string) => { this.replacement = text; })
    Row({ space: 8 }) {
      Button('审阅手动修改').enabled(!this.busy).onClick(() => { this.prepareReview(false); })
      Button('放弃修改').enabled(!this.busy).onClick(() => { this.resetEdit(); this.error = ''; })
    }
    Text('模型建议').fontSize(17).fontWeight(FontWeight.Medium).fontColor(this.ink())
    TextArea({ text: this.prompt, placeholder: '本次提示（可留空）' }).height(90).width('100%').maxLength(48_000)
      .enabled(!this.busy).onChange((text: string) => { this.prompt = text; })
    Row({ space: 10 }) {
      Toggle({ type: ToggleType.Switch, isOn: this.isolated }).enabled(!this.busy)
        .onChange((value: boolean) => { this.isolated = value; })
      Text('独立润色').fontColor(this.ink())
    }
    Text(this.isolated ? '发送选区、本次提示和显式选择的模板 / 技能。' :
      '发送上述内容及相邻正文；项目模式还会发送项目记忆。').fontSize(13).fontColor(this.muted())
    if (this.projectName.length > 0) {
      Flex({ wrap: FlexWrap.Wrap, alignItems: ItemAlign.Center }) {
        Text('模板').margin(4).fontColor(this.muted())
        Select(selectOptions(this.templates)).selected(this.templateIndex).enabled(!this.busy).margin(4)
          .onSelect((i: number) => { this.templateIndex = i; })
        Text('技能').margin(4).fontColor(this.muted())
        Select(selectOptions(this.skills)).selected(this.skillIndex).enabled(!this.busy).margin(4)
          .onSelect((i: number) => { this.skillIndex = i; })
      }
    }
    Row({ space: 8 }) {
      Button('生成建议').enabled(!this.busy && this.activeModel.length > 0)
        .onClick(() => { this.prepareReview(true); })
      if (this.activeModel.length === 0) {
        Button('设置模型…').enabled(!this.busy).onClick(() => { this.tools = Tools.Model; })
      } else {
        Text(this.activeModel).fontSize(12).fontColor(this.muted()).maxLines(2).layoutWeight(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
      }
    }.width('100%')
  }

  @Builder private reviewPanel(label: string, parts: DiffSegment[], old: boolean) {
    Column({ space: 8 }) {
      Text(label).fontSize(13).fontWeight(FontWeight.Medium).fontColor(this.muted())
      if (parts.length === 0) {
        Text('（空）').fontColor(this.muted())
      } else {
        Text() {
          ForEach(parts, (part: DiffSegment) => {
            Span(part.text).textBackgroundStyle({ color: part.changed ? (old ?
              (this.palette?.before ?? $r('app.color.review_old')) :
              (this.palette?.after ?? $r('app.color.review_new'))) : Color.Transparent })
              .decoration({ type: old && part.changed ? TextDecorationType.LineThrough : TextDecorationType.None })
          }, (part: DiffSegment, index: number) => `${index}:${part.text}`)
        }.fontSize(17).lineHeight(26).fontColor(this.ink()).width('100%')
      }
    }.width('100%').alignItems(HorizontalAlign.Start).padding(12).backgroundColor(this.surface()).borderRadius(8)
  }

  @Builder private compare() {
    Text('审阅修改').fontSize(20).fontWeight(FontWeight.Medium).fontColor(this.ink())
    Text(this.projectName ? '接受前会再次核对磁盘原稿；写入前自动备份。' : '接受只更新内存副本，导出前不会写文件。')
      .fontSize(13).fontColor(this.muted())
    Row({ space: 8 }) {
      Button(this.projectName ? '接受并写回' : '接受到副本').backgroundColor(this.accent())
        .fontColor(this.palette?.accentInk ?? $r('app.color.accent_ink')).onClick(() => { this.accept(); })
      Button('返回编辑').onClick(() => { this.step = Step.Edit; })
      Button('拒绝').onClick(() => { this.resetEdit(); this.note = '已拒绝；原稿未改。'; })
    }.enabled(!this.busy)
    this.reviewPanel('原文', this.before, true)
    this.reviewPanel('建议', this.after, false)
  }

  @Builder private reader() {
    Column() {
      if (this.step === Step.Read) {
        this.readPassage()
      } else {
        Scroll(this.editScroll) {
          Column({ space: 12 }) {
            if (this.step === Step.Edit) {
              this.editPassage()
            } else {
              this.compare()
            }
          }.width('100%').constraintSize({ maxWidth: 900 }).padding(18).alignItems(HorizontalAlign.Start)
        }.width('100%').height('100%').align(Alignment.Top).scrollBar(BarState.Auto)
      }
    }.flexGrow(1).flexShrink(1).flexBasis(0).backgroundColor(this.paper()).borderRadius(10)
  }

  @Builder private documentPane() {
    if (this.name.length === 0) {
      Column({ space: 10 }) {
        Text(this.projectName ? '请选择项目文稿' : '从原稿开始').fontSize(25).fontColor(this.ink())
        Text('打开 Markdown、LaTeX 或 DOCX；项目模式需要选择本机目录。')
          .fontSize(15).fontColor(this.muted()).textAlign(TextAlign.Center)
        Button('试用示例').enabled(!this.busy).onClick(() => { this.open(true); })
      }.width('100%').layoutWeight(1).justifyContent(FlexAlign.Center).padding(20)
    } else if (this.layout) {
      Column() {
        ForEach([this.layoutKey], (_key: number) => {
          LayoutPane({
            source: this.layoutSource, format: this.format, name: this.name, busy: !!this.busy,
            dirty: this.layoutSource !== this.layoutBase, companionPdf: this.companionPdf, swatch: this.palette,
            writesProject: this.projectName.length > 0, pdfLatex: this.pdfLatex,
            compileLatex: (value: string) => this.compileLatex(value),
            onChangeSource: (value: string) => { this.layoutSource = value; },
            onSaveSource: () => { this.saveLayout(); },
            onResetSource: () => { this.layoutSource = this.layoutBase; },
            onOpenExternal: (pdf: boolean) => { this.showExternal(pdf); },
            makeMarkdown: async (value: string): Promise<string> => {
              const draft = this.draft;
              const swatch = this.palette;
              const style: PreviewStyle | undefined = swatch ?
                { canvas: swatch.canvas, ink: swatch.ink, dark: swatch.dark } : undefined;
              return draft ? await draft.markdownPreview(value, style) : '';
            }
          })
        }, (key: number) => key.toString())
      }.width('100%').layoutWeight(1)
    } else {
      Flex({ direction: this.wide ? FlexDirection.Row : FlexDirection.Column, alignItems: ItemAlign.Stretch,
        space: { main: LengthMetrics.vp(12) } }) {
        if (!this.hideOutline) {
          this.documentOutline()
        }
        this.reader()
      }.width('100%').layoutWeight(1).padding(10)
    }
  }

  build() {
    WithTheme({ theme: this.theme(), colorMode: this.palette ?
      (this.palette.dark ? ThemeColorMode.DARK : ThemeColorMode.LIGHT) : ThemeColorMode.SYSTEM }) {
      Column() {
        this.workbenchToolbar()
        if (this.tools === Tools.None) {
          if (this.name.length > 0 || this.projectName.length > 0) {
            this.documentBar()
          }
          this.documentPane()
        } else {
          this.toolsPane()
        }
        Text(this.busy || this.error || (this.layoutSource !== this.layoutBase ? '排版草稿尚未保存。' : this.note) ||
          '手动修改不需要联网。')
          .width('100%').fontSize(13).padding({ top: 7, bottom: 7, left: 14, right: 14 })
          .fontColor(this.error && !this.busy ? $r('app.color.warning') : this.muted())
          .backgroundColor(this.paper()).border({ width: { top: 1 }, color: this.palette?.border ?? $r('app.color.line') })
      }.width('100%').height('100%').backgroundColor(this.surface())
        .keyboardShortcut('S', [ModifierKey.CTRL], () => { this.saveShortcut(); })
        .onAreaChange((_, area: Area) => { this.wide = parseFloat(area.width.toString()) >= 760; })
    }
  }
}
