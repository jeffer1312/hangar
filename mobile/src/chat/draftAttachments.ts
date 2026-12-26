import { Directory, File, FileMode, Paths } from 'expo-file-system';
import { registrarDiag } from '@hangar/core';
import { HEADER_READ, PCM_BYTES_PER_MS, wavDataOffset } from '../features/ditado/livePieces';
import type { DraftAttachment } from '../stores/drafts';
import { prefs } from '../stores/prefs';
import * as m from '@hangar/core/src/paraglide/messages';

let sequence = 0;
const attachmentDirectory = () => new Directory(Paths.document, 'draft-attachments');

export async function retainDraftAttachment<T extends DraftAttachment>(attachment: T): Promise<T> {
  const directory = attachmentDirectory();
  directory.create({ idempotent: true, intermediates: true });
  const extension = attachment.name.match(/\.[a-zA-Z0-9]{1,10}$/)?.[0] ?? '';
  const destination = new File(directory, `${Date.now()}-${++sequence}${extension}`);
  await new File(attachment.uri).copy(destination, { overwrite: false });
  if (!destination.exists) throw new Error(m.draft_write_error());
  return { ...attachment, uri: destination.uri };
}

// A pasta do app no iPhone: `…/Containers/Data/Application/<id>/`. O id pode mudar numa atualização.
const CONTAINER = /file:\/\/[^"]*?\/Containers\/Data\/Application\/[^/"]+\//;

/** Passa os endereços guardados para a pasta de hoje. Roda ao abrir o app, antes de qualquer leitura de rascunho, ditado ou criação. */
export function relocateStoredFiles(): void {
  try {
    const home = CONTAINER.exec(Paths.document.uri)?.[0];
    if (!home) return;
    const stored = new RegExp(`"uri":"${CONTAINER.source}`, 'g');
    for (const key of prefs.getAllKeys()) {
      if (!/^(draft|create\.attempt|dictation\.pending|sharedIntake)\.v1/.test(key)) continue;
      const raw = prefs.getString(key);
      const moved = raw?.replace(stored, () => `"uri":"${home}`);
      if (moved !== undefined && moved !== raw) prefs.set(key, moved);
    }
  } catch (e) {
    registrarDiag({ evento: 'dictation.recording_failed', nivel: 'erro', codigo: 'stored_files_not_relocated', detalhe: e instanceof Error ? e.message : undefined });
  }
}

export const draftFileExists = (uri: string): boolean => new File(uri).exists;

/** As gravações de voz na pasta do app, com dono ou sem. */
export function draftRecordings(): string[] {
  const directory = attachmentDirectory();
  return directory.exists ? directory.list().map((entry) => entry.uri).filter((uri) => /\.(wav|m4a)$/.test(uri)) : [];
}

/** Fecha o WAV que o app encerrado deixou aberto: grava no cabeçalho o tamanho do que foi falado. Devolve a duração em ms; zero =
 *  não há fala a recuperar. No lugar, e não numa cópia: meia hora de fala são 57 MB. */
export function repairRecording(uri: string): number {
  const file = new File(uri);
  if (!file.exists) return 0;
  const handle = file.open(FileMode.ReadWrite);
  try {
    const size = handle.size ?? 0;
    handle.offset = 0;
    const at = wavDataOffset(handle.readBytes(Math.min(size, HEADER_READ)));
    if (at === null || size <= at) return 0;
    for (const [offset, value] of [[4, size - 8], [at - 4, size - at]]) {
      const bytes = new Uint8Array(4);
      new DataView(bytes.buffer).setUint32(0, value, true);
      handle.offset = offset;
      handle.writeBytes(bytes);
    }
    return (size - at) / PCM_BYTES_PER_MS;
  } finally { handle.close(); }
}

// Um segmento gerado evita atravessar pastas ou apagar uma seleção externa.
export function isRetained(uri: string): boolean {
  const prefix = `${attachmentDirectory().uri.replace(/\/$/, '')}/`;
  return uri.startsWith(prefix) && /^\d+-\d+(?:\.[a-zA-Z0-9]{1,10})?$/.test(uri.slice(prefix.length));
}

export function removeDraftAttachment(uri: string): void {
  if (!isRetained(uri)) return;
  const file = new File(uri);
  if (file.exists) file.delete();
}
