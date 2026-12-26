import type { ResolvedSharePayload } from 'expo-sharing';
import type { PickedAttachment } from '../../ui/attachmentPicker';

export type IncomingShare = {
  files: PickedAttachment[];
  text: string;
  /** O texto é só um endereço. */
  link: boolean;
};

// O Android devolve `file:/pasta`, que o expo-file-system não abre.
const fileUri = (uri: string) => uri.replace(/^file:\/(?!\/)/, 'file:///');

function lastSegment(uri: string): string {
  const name = uri.split('/').pop() ?? '';
  try { return decodeURIComponent(name); } catch { return name; }
}

/** O que outro app mandou pelo Compartilhar; nulo quando não há nada. Rejeita quando um arquivo não pôde ser lido. */
export async function readIncomingShare(): Promise<IncomingShare | null> {
  const { getResolvedSharedPayloadsAsync, getSharedPayloads } = await import('expo-sharing');
  const raw = getSharedPayloads();
  const isText = (type: string) => type === 'text' || type === 'url';
  const texts = raw.filter((p) => isText(p.shareType) && p.value.trim());
  let resolved: ResolvedSharePayload[] = [];
  // Resolver abre a rede para cada link: sem arquivo não é preciso.
  if (raw.some((p) => !isText(p.shareType))) {
    // No iOS o valor cru já é o arquivo: um link sem rede no meio não impede o resto.
    resolved = await getResolvedSharedPayloadsAsync().catch(() => []);
  }
  const files = raw.flatMap((p, i): PickedAttachment[] => {
    if (isText(p.shareType)) return [];
    const full = resolved[i];
    const uri = fileUri(full?.contentUri ?? p.value);
    if (!uri.startsWith('file://')) throw new Error('shared_file_unreadable');
    return [{
      uri,
      name: full?.originalName || lastSegment(uri) || 'arquivo',
      mime: full?.contentMimeType || p.mimeType || 'application/octet-stream',
      kind: p.shareType === 'image' ? 'image' : 'file',
      size: full?.contentSize ?? undefined,
    }];
  });
  if (!files.length && !texts.length) return null;
  return {
    files,
    text: [...new Set(texts.map((p) => p.value.trim()))].join('\n'),
    link: texts.length === 1 && texts[0].shareType === 'url',
  };
}

/** Apaga o que o sistema guardou deste compartilhamento, inclusive os arquivos. */
export async function forgetIncomingShare(): Promise<void> {
  try { (await import('expo-sharing')).clearSharedPayloads(); } catch (e) { console.warn('shared_clear_failed', e); }
}

/** Foto HEIC vira JPEG, como na escolha pela galeria: os agentes não leem HEIC. */
export async function readableImage(file: PickedAttachment): Promise<PickedAttachment> {
  if (!/^image\/hei[cf]/i.test(file.mime) && !/\.hei[cf]$/i.test(file.name)) return file;
  try {
    const { ImageManipulator, SaveFormat } = await import('expo-image-manipulator');
    const image = await ImageManipulator.manipulate(file.uri).renderAsync();
    const { uri } = await image.saveAsync({ format: SaveFormat.JPEG, compress: 0.8 });
    return { uri, name: `${file.name.replace(/\.[^.]+$/, '')}.jpg`, mime: 'image/jpeg', kind: 'image' };
  } catch (e) {
    // Segue a foto original: melhor chegar em HEIC do que não chegar.
    console.warn('shared_heic_convert_failed', e);
    return file;
  }
}
