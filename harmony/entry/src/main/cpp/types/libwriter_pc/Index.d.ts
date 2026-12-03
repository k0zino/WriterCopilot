export interface BlockRow {
  index: number;
  label: string;
  preview: string;
}

export interface BlockSpan {
  text: string;
  face: string;
  fixed: boolean;
}

export interface BlockText {
  text: string;
  marker: string;
  heading: number;
  opaque: boolean;
  clipped: boolean;
  spans: BlockSpan[];
}

export interface DiffSegment {
  text: string;
  changed: boolean;
}

export interface ModelInput {
  endpoint: string;
  model: string;
  key: string;
}

export interface RequestScope {
  prompt: string;
  isolated: boolean;
  template: string;
  skill: string;
}

export interface Banks {
  templates: string[];
  skills: string[];
}

export interface Swatch {
  id: string;
  name: string;
  dark: boolean;
  canvas: string;
  panel: string;
  ink: string;
  muted: string;
  accent: string;
  accentInk: string;
  border: string;
  before: string;
  after: string;
}

export interface Appearance {
  chosen: string;
  swatches: Swatch[];
}

export interface PreviewStyle {
  canvas: string;
  ink: string;
  dark: boolean;
}

export class Draft {
  private constructor();
  readonly name: string;
  readonly format: string;
  readonly source?: string;
  readonly diskPath?: string;
  readonly companionPdf: string;
  readonly blockCount: number;
  /** Returns up to 80 blocks starting at the given index. */
  rows(start: number): BlockRow[];
  blockText(index: number): BlockText;
  /** Offsets are UTF-16 code units; omit both to select a whole block. */
  select(index: number, start?: number, end?: number): Passage;
  markdownPreview(text: string, style?: PreviewStyle): Promise<string>;
  compilePdfLatex(text: string, resourceDir: string, cacheDir: string): Promise<LatexPdf>;
  saveSource(text: string): Promise<Draft>;
  exportCopy(uri: string): Promise<void>;
}

export class LatexPdf {
  private constructor();
  readonly path: string;
  release(): Promise<void>;
}

export class Passage {
  private constructor();
  readonly encoded: string;
  review(replacement: string): Promise<Review>;
  suggest(config: ModelInput, scope: RequestScope): Promise<Review>;
}

export class Review {
  private constructor();
  readonly replacement: string;
  readonly before: DiffSegment[];
  readonly after: DiffSegment[];
  accept(): Promise<Draft>;
}

export class Workspace {
  private constructor();
  readonly name: string;
  documents(): Promise<string[]>;
  load(relative: string): Promise<Draft>;
  banks(): Promise<Banks>;
  memory(): Promise<string>;
  saveMemory(text: string): Promise<void>;
  saveTemplate(label: string, prompt: string): Promise<void>;
  importSkill(name: string, parentName: string, fd: number): Promise<string>;
}

export function loadDraft(name: string, fd: number): Promise<Draft>;
export function loadSample(): Draft;
export function openWorkspace(uri: string): Promise<Workspace>;
export function validateModel(config: ModelInput): void;
export function pdfLatexAvailable(resourceDir: string): boolean;
export function loadAppearance(dir: string): Promise<Appearance>;
export function choosePalette(dir: string, id: string): Promise<Appearance>;
export function importPalette(dir: string, name: string, fd: number): Promise<Appearance>;
