import { fileAuthHeader, uploadFromDiskForServer, uploadUrlNative, waitUploadMediaForServer, type Server } from '@hangar/core';
import { diskFileSize, sendFromDisk } from '../net/uploadFromDisk';
import type { PickedAttachment } from '../ui/attachmentPicker';

/** O rascunho não gravou o upload: não é falha do upload, e quem gravou já avisou a pessoa. */
export class DraftSaveError extends Error {}

/** O que o upload grava no anexo do rascunho. Os quatro campos vão sempre, para trocar o que havia. */
export type UploadedFields = {
  uploadedPath: string;
  uploadedMediaId: string | undefined;
  uploadedFrames: string[] | undefined;
  uploadedSpeech: string | undefined;
};

const GONE_CHECK_MS = 5_000;
/** O servidor apaga uploads por idade. Só o 404 prova que o arquivo saiu: sem resposta, o envio segue e a falha dele aparece. */
export async function uploadGone(server: Server, session: string, path: string): Promise<boolean> {
  try {
    const url = uploadUrlNative(session, path.split(/[\\/]/).pop() ?? path, server);
    return (await fetch(url, { method: 'HEAD', headers: fileAuthHeader(server), signal: AbortSignal.timeout(GONE_CHECK_MS) })).status === 404;
  } catch { return false; }
}

/**
 * Sobe o anexo do disco e, no vídeo, espera os quadros e a fala. `save` grava cada etapa no rascunho:
 * o caminho e o id da mídia vão antes da espera, para o app fechado no meio não subir o vídeo de novo.
 * `pending` retoma a espera de um vídeo já subido.
 */
export async function uploadAttachment(
  server: Server,
  session: string,
  attach: PickedAttachment,
  save: (fields: UploadedFields) => void,
  opts: { pending?: { path: string; mediaId: string } | null; signal?: AbortSignal } = {},
): Promise<UploadedFields> {
  let fields: UploadedFields;
  if (opts.pending) {
    fields = { uploadedPath: opts.pending.path, uploadedMediaId: opts.pending.mediaId, uploadedFrames: undefined, uploadedSpeech: undefined };
  } else {
    const size = attach.size ?? await diskFileSize(attach.uri);
    const saved = await uploadFromDiskForServer(server, session, { name: attach.name, type: attach.mime, size }, sendFromDisk(attach.uri));
    fields = { uploadedPath: saved.path, uploadedMediaId: saved.media_id, uploadedFrames: undefined, uploadedSpeech: undefined };
    save(fields);
  }
  if (!fields.uploadedMediaId) return fields;
  const media = await waitUploadMediaForServer(server, session, fields.uploadedMediaId, opts.signal);
  fields = { uploadedPath: fields.uploadedPath, uploadedMediaId: undefined, uploadedFrames: media?.frames ?? [], uploadedSpeech: media?.transcript ?? '' };
  save(fields);
  return fields;
}
