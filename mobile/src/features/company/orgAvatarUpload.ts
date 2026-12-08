import * as ImagePicker from 'expo-image-picker';
import { Image, type ImageRef } from 'expo-image';
import { File } from 'expo-file-system';
import { ORG_AVATAR_SIDE } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { isDenied } from '../../ui/attachmentPicker';
import { orgAvatarPayload, type OrgAvatarPayload } from './helpers';

/** Escolhe a foto na galeria (recorte quadrado) e devolve a miniatura de 128 px pronta para enviar; null = cancelou.
 *  Falha vira Error com o texto da tela. */
export async function pickOrgAvatar(): Promise<OrgAvatarPayload | null> {
  let res: ImagePicker.ImagePickerResult;
  try {
    res = await ImagePicker.launchImageLibraryAsync({
      mediaTypes: ['images'],
      allowsEditing: true,
      aspect: [1, 1],
      quality: 1,
      // HEIC vira JPEG: o Connect guarda só PNG, JPEG e WebP.
      preferredAssetRepresentationMode: ImagePicker.UIImagePickerPreferredAssetRepresentationMode.Compatible,
    });
  } catch (e) {
    if (isDenied(e)) throw new Error(m.composer_sem_acesso_fotos());
    throw e;
  }
  const asset = res.canceled ? undefined : res.assets?.[0];
  if (!asset) return null;
  const payload = orgAvatarPayload(await readReduced(asset.uri));
  if (payload === 'too_big') throw new Error(m.company_photo_too_big());
  if (payload === 'unreadable') throw new Error(m.company_photo_unreadable());
  return payload;
}

// O expo-image reduz na decodificação, mas só entrega os bytes pelo cache em disco dele: grava a cópia reduzida
// numa chave nova e lê o arquivo.
async function readReduced(uri: string): Promise<string> {
  let ref: ImageRef | null = null;
  try {
    ref = await Image.loadAsync(uri, { maxWidth: ORG_AVATAR_SIDE, maxHeight: ORG_AVATAR_SIDE });
    const key = `https://org-avatar.hangar.invalid/${Date.now()}`;
    await Image.writeToCacheAsync(ref, key);
    const path = await Image.getCachePathAsync(key);
    if (!path) throw new Error('org_avatar_cache_miss');
    return await new File(path.startsWith('file://') ? path : `file://${path}`).base64();
  } catch (e) {
    console.warn('org_avatar_read_failed', e);
    throw new Error(m.company_photo_unreadable());
  } finally {
    ref?.release();
  }
}
