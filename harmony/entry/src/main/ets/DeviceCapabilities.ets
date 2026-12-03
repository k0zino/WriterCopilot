import { deviceInfo } from '@kit.BasicServicesKit';

// Use the same probes for feature gating and for the local device report.
export function canPickProjectFolder(): boolean {
  return canIUse('SystemCapability.FileManagement.UserFileService.FolderSelection');
}

export function canPreviewMarkdown(): boolean {
  return canIUse('SystemCapability.Web.Webview.Core');
}

export function canUsePdfKit(): boolean {
  return canIUse('SystemCapability.OfficeService.PDFService.Core');
}

export function canUseAssetStore(): boolean {
  return canIUse('SystemCapability.Security.Asset');
}

function available(value: boolean): string {
  return value ? '系统声明可用' : '系统未声明';
}

export function localDeviceReport(isTabletBuild: boolean, hasLatex: boolean): string {
  // No device IDs, credentials, manuscript data, or network probes.
  return [
    `测试包：${isTabletBuild ? '平板（tablet）' : '鸿蒙 PC（2in1）'}`,
    `机型：${deviceInfo.marketName || deviceInfo.productModel || '未知'}`,
    `系统：${deviceInfo.osFullName || '未知'} · API ${deviceInfo.sdkApiVersion}`,
    `系统设备类型：${deviceInfo.deviceType || '未知'}`,
    '',
    `项目目录选择：${available(canPickProjectFolder())}`,
    `Markdown 实时预览：${available(canPreviewMarkdown())}`,
    `PDF Kit：${available(canUsePdfKit())}`,
    `模型设置安全存储：${available(canUseAssetStore())}`,
    `pdfLaTeX 实验引擎：${hasLatex ? '找到文件，尚未验证启动' : '此安装未检测到'}`
  ].join('\n');
}
