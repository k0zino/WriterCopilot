import { BlockText, Draft } from 'libwriter_pc.so';

export class ReadingRow {
  readonly index: number;
  readonly revision: number;
  readonly key: string;
  readonly block: BlockText;

  constructor(index: number, revision: number, block: BlockText) {
    this.index = index;
    this.revision = revision;
    this.key = `${revision}:${index}`;
    this.block = block;
  }
}

// ArkUI only requests bodies as their rows are laid out. The outline needs
// short labels for a whole page; it does not load a document's full text runs.
export class ReadingPage implements IDataSource {
  private draft?: Draft;
  private start: number = 0;
  private length: number = 0;
  private revision: number = 0;
  private listeners: DataChangeListener[] = [];

  reset(draft: Draft | undefined, start: number, count: number): void {
    this.draft = draft;
    this.start = start;
    this.length = count;
    this.revision++;
    this.listeners.forEach((listener: DataChangeListener) => { listener.onDataReloaded(); });
  }

  owns(row: ReadingRow): boolean {
    return row.revision === this.revision;
  }

  totalCount(): number {
    return this.length;
  }

  getData(index: number): ReadingRow {
    const position = this.start + index;
    const block = this.draft?.blockText(position);
    if (!block) {
      throw new Error('文稿未载入。');
    }
    return new ReadingRow(position, this.revision, block);
  }

  registerDataChangeListener(listener: DataChangeListener): void {
    if (!this.listeners.includes(listener)) {
      this.listeners.push(listener);
    }
  }

  unregisterDataChangeListener(listener: DataChangeListener): void {
    this.listeners = this.listeners.filter((other: DataChangeListener) => other !== listener);
  }
}
