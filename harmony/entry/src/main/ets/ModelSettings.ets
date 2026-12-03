import { util } from '@kit.ArkTS';
import { asset } from '@kit.AssetStoreKit';
import { BusinessError } from '@kit.BasicServicesKit';
import { ModelInput, validateModel } from 'libwriter_pc.so';
import { canUseAssetStore } from './DeviceCapabilities';

const NOT_FOUND: number = 24000002;

function identity(): asset.AssetMap {
  const alias = new util.TextEncoder().encodeInto('writer-copilot-model-v1');
  const attrs: asset.AssetMap = new Map();
  attrs.set(asset.Tag.ALIAS, alias);
  return attrs;
}

export async function readModelSettings(): Promise<ModelInput | undefined> {
  if (!canUseAssetStore()) {
    return undefined;
  }
  const query = identity();
  query.set(asset.Tag.RETURN_TYPE, asset.ReturnType.ALL);
  try {
    const entries = await asset.query(query);
    const payload = entries[0]?.get(asset.Tag.SECRET);
    if (!(payload instanceof Uint8Array)) {
      return undefined;
    }
    const settings = JSON.parse(util.TextDecoder.create('utf-8').decodeToString(payload)) as ModelInput;
    validateModel(settings);
    return settings;
  } catch (error) {
    if ((error as BusinessError).code === NOT_FOUND) {
      return undefined;
    }
    // Don't put secret-store errors or malformed secret data in logs or UI.
    throw new Error('无法读取已保存的模型配置。可重新配置或只在本次使用。');
  }
}

export async function rememberModelSettings(settings: ModelInput): Promise<void> {
  if (!canUseAssetStore()) {
    throw new Error('此设备不支持安全存储。请使用「本次使用」。');
  }
  // Store the endpoint and token together; an old key must never accidentally
  // be used with a different endpoint. Nothing is saved in preferences or project files.
  const secret = new util.TextEncoder().encodeInto(JSON.stringify(settings));
  if (secret.byteLength > 1024) {
    throw new Error('设置超出安全存储的 1 KB 限制。请使用「本次使用」。');
  }
  const attrs = identity();
  attrs.set(asset.Tag.SECRET, secret);
  attrs.set(asset.Tag.SYNC_TYPE, asset.SyncType.NEVER);
  attrs.set(asset.Tag.CONFLICT_RESOLUTION, asset.ConflictResolution.OVERWRITE);
  try {
    await asset.add(attrs);
  } catch (_) {
    throw new Error('未能保存到系统安全存储，旧设置不变。');
  }
}

export async function forgetModelSettings(): Promise<void> {
  if (!canUseAssetStore()) {
    return;
  }
  try {
    await asset.remove(identity());
  } catch (error) {
    if ((error as BusinessError).code !== NOT_FOUND) {
      throw new Error('无法清除系统安全存储中的模型设置。');
    }
  }
}
