import { File } from 'expo-file-system';
import type { ResolvedSharePayload, SharePayload } from 'expo-sharing';
import { retainDraftAttachment } from '../../chat/draftAttachments';
import type { PickedAttachment } from '../../ui/attachmentPicker';

export type IncomingShare = {
  files: PickedAttachment[];
  text: string;
  /** O texto é só um endereço. */
  link: boolean;
};

// O Android devolve `file:/pasta`, que o expo-file-system não abre.
const fileUri = (uri: string) => uri.replace(/^file:\/(?!\/)/, 'file:///');

// O Android chama de texto todo arquivo `text/*` (csv, md), com o endereço dele no valor.
const isFile = ({ shareType, value }: SharePayload) => (shareType !== 'text' && shareType !== 'url') || /^content:\/\/\S+$/.test(value);

function lastSegment(uri: string): string {
  const name = uri.split('/').pop() ?? '';
  try { return decodeURIComponent(name); } catch { return name; }
}

/** O que outro app mandou pelo Compartilhar; nulo quando não há nada. Rejeita quando um arquivo não pôde ser lido. */
export async function readIncomingShare(): Promise<IncomingShare | null> {
  const { getResolvedSharedPayloadsAsync, getSharedPayloads } = await import('expo-sharing');
  const raw = getSharedPayloads();
  const texts = raw.filter((p) => !isFile(p) && p.value.trim());
  // No iOS o valor já é o arquivo. Resolver abre pela rede cada link que veio junto: só o Android, que ainda precisa da cópia, resolve.
  const resolved: ResolvedSharePayload[] = raw.some((p) => isFile(p) && !p.value.startsWith('file:'))
    ? await getResolvedSharedPayloadsAsync() : [];
  const files = raw.flatMap((p): PickedAttachment[] => {
    if (!isFile(p)) return [];
    // Pelo endereço, não pela posição: outro compartilhamento pode ter chegado entre as duas leituras.
    const full = resolved.find((r) => r.value === p.value);
    const uri = fileUri(full?.contentUri ?? p.value);
    // O Android devolve o endereço da cópia mesmo quando ela falhou.
    const file = uri.startsWith('file://') ? new File(uri) : null;
    if (!file?.exists) throw new Error('shared_file_unreadable');
    return [{
      uri,
      name: full?.originalName || lastSegment(uri) || 'arquivo',
      mime: full?.contentMimeType || p.mimeType || 'application/octet-stream',
      kind: p.shareType === 'image' ? 'image' : 'file',
      size: file.size || undefined,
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

async function heicToJpeg(uri: string): Promise<string> {
  const { ImageManipulator, SaveFormat } = await import('expo-image-manipulator');
  const context = ImageManipulator.manipulate(uri);
  try {
    const image = await context.renderAsync();
    try { return (await image.saveAsync({ format: SaveFormat.JPEG, compress: 0.8 })).uri; } finally { image.release(); }
  } finally { context.release(); }
}

/** A cópia do arquivo na pasta do app. Foto HEIC vira JPEG, como na escolha pela galeria: os agentes não leem HEIC. */
export async function keepSharedFile(file: PickedAttachment): Promise<PickedAttachment> {
  if (!/^image\/hei[cf]/i.test(file.mime) && !/\.hei[cf]$/i.test(file.name)) return retainDraftAttachment(file);
  let uri: string;
  try { uri = await heicToJpeg(file.uri); } catch (e) {
    // Segue a foto original: melhor chegar em HEIC do que não chegar.
    console.warn('shared_heic_convert_failed', e);
    return retainDraftAttachment(file);
  }
  const jpeg = new File(uri);
  try {
    return await retainDraftAttachment({ uri, name: `${file.name.replace(/\.[^.]+$/, '')}.jpg`, mime: 'image/jpeg', kind: 'image', size: jpeg.size || undefined });
  } finally {
    try { jpeg.delete(); } catch { /* sobra só um arquivo no cache */ }
  }
}
