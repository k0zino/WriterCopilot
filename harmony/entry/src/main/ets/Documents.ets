import { common, Want, wantConstant } from '@kit.AbilityKit';
import { fileIo, fileUri, picker } from '@kit.CoreFileKit';
import { Appearance, Draft, Workspace, importPalette, loadDraft, openWorkspace } from 'libwriter_pc.so';
import { canPickProjectFolder } from './DeviceCapabilities';

export class OpenedDraft {
  readonly uri: string;
  readonly draft: Draft;

  constructor(uri: string, draft: Draft) {
    this.uri = uri;
    this.draft = draft;
  }
}

async function chooseFile(context: common.UIAbilityContext, filter: string): Promise<string | undefined> {
  const options = new picker.DocumentSelectOptions();
  options.maxSelectNumber = 1;
  options.fileSuffixFilters = [filter];
  const uris = await new picker.DocumentViewPicker(context).select(options);
  return uris[0];
}

export async function openDocument(context: common.UIAbilityContext): Promise<OpenedDraft | undefined> {
  const uri = await chooseFile(context, '文稿|.md,.markdown,.tex,.docx');
  return uri === undefined ? undefined : new OpenedDraft(uri, await reloadDocument(uri));
}

export async function reloadDocument(uri: string): Promise<Draft> {
  const name = new fileUri.FileUri(uri).name;
  const file = await fileIo.open(uri, fileIo.OpenMode.READ_ONLY | fileIo.OpenMode.NONBLOCK);
  try {
    return await loadDraft(name, file.fd);
  } finally {
    await fileIo.close(file);
  }
}

export async function chooseProject(context: common.UIAbilityContext): Promise<Workspace | undefined> {
  if (!canPickProjectFolder()) {
    throw new Error('此设备不支持项目目录授权，请单独打开文稿。');
  }
  const options = new picker.DocumentSelectOptions();
  options.maxSelectNumber = 1;
  options.selectMode = picker.DocumentSelectMode.FOLDER;
  const uris = await new picker.DocumentViewPicker(context).select(options);
  if (!uris.length) {
    return undefined;
  }
  if (new fileUri.FileUri(uris[0]).isRemoteUri()) {
    throw new Error('请选择本机项目目录。');
  }
  return await openWorkspace(uris[0]);
}

export async function importProjectSkill(context: common.UIAbilityContext, project: Workspace):
  Promise<string | undefined> {
  const uri = await chooseFile(context, '技能（SKILL.md）|.md');
  if (uri === undefined) {
    return undefined;
  }
  const chosen = new fileUri.FileUri(uri);
  let parentName = '';
  try {
    parentName = new fileUri.FileUri(chosen.getFullDirectoryUri()).name;
  } catch (_) {
    // A frontmatter name still works with providers that don't disclose the parent.
  }
  const file = await fileIo.open(uri, fileIo.OpenMode.READ_ONLY | fileIo.OpenMode.NONBLOCK);
  try {
    return await project.importSkill(chosen.name, parentName, file.fd);
  } finally {
    await fileIo.close(file);
  }
}

export async function importPaletteFile(context: common.UIAbilityContext, dir: string): Promise<Appearance | undefined> {
  const uri = await chooseFile(context, 'Ptyxis 配色|.palette');
  if (uri === undefined) {
    return undefined;
  }
  const name = new fileUri.FileUri(uri).name;
  const file = await fileIo.open(uri, fileIo.OpenMode.READ_ONLY | fileIo.OpenMode.NONBLOCK);
  try {
    return await importPalette(dir, name, file.fd);
  } finally {
    await fileIo.close(file);
  }
}

export async function exportDocument(context: common.UIAbilityContext, draft: Draft): Promise<string | undefined> {
  const name = draft.name;
  const suffixStart = name.lastIndexOf('.');
  const suffix = name.slice(suffixStart);
  const options = new picker.DocumentSaveOptions();
  options.newFileNames = [`${name.slice(0, suffixStart)}-修订稿${suffix}`];
  options.fileSuffixChoices = [`${draft.format}|${suffix}`];
  // The picker grants a name; native code creates it exclusively, without truncate.
  options.autoCreateEmptyFile = false;
  const uris = await new picker.DocumentViewPicker(context).save(options);
  if (!uris.length) {
    return undefined;
  }
  const destination = new fileUri.FileUri(uris[0]);
  if (destination.isRemoteUri()) {
    throw new Error('请将副本导出到本机目录。');
  }
  await draft.exportCopy(uris[0]);
  return destination.name;
}

export async function openExternal(context: common.UIAbilityContext, draft: Draft, selectedUri: string): Promise<void> {
  const uri = selectedUri || (draft.diskPath === undefined ? '' : fileUri.getUriFromPath(draft.diskPath));
  if (!uri) {
    throw new Error('内置示例没有外部原稿，导出副本后可在文件管理器打开。');
  }
  await viewUri(context, uri, draft.format === 'DOCX' ? 'com.microsoft.word.docx' : 'general.plain-text');
}

export async function chooseLocalPdf(context: common.UIAbilityContext): Promise<string | undefined> {
  const uri = await chooseFile(context, 'PDF|.pdf');
  if (uri !== undefined && (!uri.startsWith('file://') || new fileUri.FileUri(uri).isRemoteUri())) {
    throw new Error('请选择本机 PDF，不支持远程文件。');
  }
  return uri;
}

export async function viewPdf(context: common.UIAbilityContext, authorizedUri: string): Promise<void> {
  await viewUri(context, authorizedUri, 'com.adobe.pdf');
}

export async function openCompanionPdf(context: common.UIAbilityContext, path: string): Promise<void> {
  if (!path.startsWith('/')) {
    throw new Error('找不到项目中的同名 PDF。');
  }
  await viewPdf(context, fileUri.getUriFromPath(path));
}

async function viewUri(context: common.UIAbilityContext, uri: string, type: string): Promise<void> {
  const want: Want = {
    action: 'ohos.want.action.viewData',
    uri: uri,
    type: type,
    flags: wantConstant.Flags.FLAG_AUTH_READ_URI_PERMISSION
  };
  await context.startAbility(want);
}
