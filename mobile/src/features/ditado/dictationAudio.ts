import {
  draftFileExists, draftRecordings, isRetained, removeDraftAttachment, repairRecording, retainDraftAttachment,
} from '../../chat/draftAttachments';
import type { DraftAttachment } from '../../stores/drafts';
import {
  DISCARD_UNDO_MS, chatScreen, dictationMemory, fileIsHeld, forgetDictations, newDictationId, reportPending, savePending, setDictationBusy,
  usePendingDictations, type PendingDictation,
} from '../../stores/pendingDictations';

type Recorded = Omit<PendingDictation, 'id' | 'silent' | 'recording'>;

const all = () => usePendingDictations.getState().items;
const patch = (id: string, change: Partial<PendingDictation>) => savePending(all().map((x) => (x.id === id ? { ...x, ...change } : x)));

// ponytail: um áudio que a pessoa anexou e cuja cópia sobrou na pasta também volta; só acontece com o registro ilegível.
function ownerless(): PendingDictation[] {
  return draftRecordings().filter((uri) => !fileIsHeld(uri)).map((uri) => {
    const [name, extension] = uri.slice(uri.lastIndexOf('/') + 1).split('.');
    return { id: name, screen: 'create', serverId: '', uri, name: `ditado.${extension}`, mime: `audio/${extension}` };
  });
}

/** Na primeira tela que dita: o que o app encerrado deixou no meio volta como áudio à espera. */
export async function recoverPending(): Promise<void> {
  try {
    if (usePendingDictations.getState().damaged) {
      savePending([...ownerless(), ...all()]);
      usePendingDictations.setState({ damaged: false });
    }
  } catch (e) { reportPending('ownerless_audio_unread', 'erro', e); }
  for (const item of all()) {
    try {
      // Só WAV é registrado durante a fala: o .m4a cortado não abre.
      const durationMs = item.recording ? repairRecording(item.uri) : item.durationMs;
      if (item.recording ? !durationMs : !draftFileExists(item.uri)) {
        reportPending('pending_audio_missing', 'erro');
        forgetDictations([item.id]);
        continue;
      }
      const copying = !isRetained(item.uri) && !usePendingDictations.getState().busy.has(item.id);
      if (copying) setDictationBusy([item.id], true);
      if (item.recording) patch(item.id, { recording: undefined, durationMs });
      if (copying) {
        await retain(item);
        setDictationBusy([item.id], false);
      }
    } catch (e) { reportPending('pending_audio_unreadable', 'aviso', e); }
  }
}
void recoverPending();

/** Copia para a pasta do app; sem espaço, segue com o arquivo do gravador, que o sistema pode limpar. */
async function retain(item: PendingDictation): Promise<PendingDictation> {
  try {
    const { uri } = await retainDraftAttachment({ uri: item.uri, name: item.name, mime: item.mime, kind: 'file' });
    patch(item.id, { uri });
    return { ...item, uri };
  } catch (e) {
    reportPending('local_copy_failed', 'erro', e);
    return item;
  }
}

/** O microfone abriu: o endereço vai ao disco, para a fala voltar se o app morrer antes de parar. */
export function beginRecording(audio: Recorded): void {
  savePending([...all(), { ...audio, id: newDictationId(), recording: true }]);
}

/** A gravação cancelada pela pessoa não volta. */
export function endRecording(uri: string): void {
  forgetDictations(all().filter((x) => x.recording && x.uri === uri).map((x) => x.id));
}

/** Registra a gravação que acabou e a copia para a pasta do app. `claimed`: já nasce com quem vai transcrevê-la. */
export async function keepDictation({ file, ...audio }: Recorded & { file: File | null }, claimed: boolean): Promise<PendingDictation> {
  const item: PendingDictation = { ...audio, id: newDictationId() };
  if (file) dictationMemory.set(item.id, file);
  // Sem quem a transcreva, só aparece depois da cópia: antes, a conversa anexaria o arquivo que o sistema pode limpar.
  setDictationBusy([item.id], true);
  // Antes da cópia, com o arquivo do gravador: o app que morre no meio dela ainda o acha.
  savePending([...all().filter((x) => !(x.recording && x.uri === item.uri)), item]);
  const kept = await retain(item);
  if (!claimed) setDictationBusy([item.id], false);
  return kept;
}

/** Reserva o áudio para uma transcrição; nulo quando outra tela já o usa, ele foi apagado ou já saiu. */
export function claimDictation(id: string): PendingDictation | null {
  const { items, busy, discarded } = usePendingDictations.getState();
  const item = items.find((x) => x.id === id);
  if (!item || busy.has(id) || discarded.has(id)) return null;
  setDictationBusy([id], true);
  return item;
}

/** A transcrição acabou sem entregar o texto: o áudio volta a esperar. */
export function releaseDictation(id: string, silent = false): void {
  const item = all().find((x) => x.id === id);
  if (item && !!item.silent !== silent) patch(id, { silent: silent || undefined });
  setDictationBusy([id], false);
}

/** O texto está no campo e no disco, e o áudio fica com ele. `serverId`: a máquina que transcreveu é a que refaz as versões. */
export function deliverDictation(id: string, serverId: string): void {
  patch(id, { delivered: true, silent: undefined, serverId });
  // Meia hora de fala são 57 MB, e quem toca lê do arquivo.
  dictationMemory.delete(id);
  setDictationBusy([id], false);
}

/** O texto foi ao disco, ou o Desfazer do que foi apagado deixou de valer: só aqui o arquivo sai do disco. */
export function dropDictation(id: string): void {
  const uri = all().find((x) => x.id === id)?.uri;
  forgetDictations([id]);
  if (!uri) return;
  try { removeDraftAttachment(uri); } catch (e) { reportPending('local_copy_not_removed', 'aviso', e); }
}

/** Apagado pela pessoa, também no meio de uma repetição. O prazo corre aqui, e não na tela, que pode fechar antes dele. */
export function discardDictation(id: string): void {
  const { discarded } = usePendingDictations.getState();
  if (discarded.has(id) || !all().some((x) => x.id === id)) return;
  const at = Date.now();
  usePendingDictations.setState({ discarded: new Map(discarded).set(id, at) });
  setDictationBusy([id], false);
  setTimeout(() => { if (usePendingDictations.getState().discarded.get(id) === at) dropDictation(id); }, DISCARD_UNDO_MS);
}

export function undoDiscard(id: string): void {
  const discarded = new Map(usePendingDictations.getState().discarded);
  if (discarded.delete(id)) usePendingDictations.setState({ discarded });
}

/** O áudio sai do rascunho de uma conversa e espera aqui: apagado com Desfazer, ou sem fala para ir na mensagem. Falso = não foi ao
 *  disco, e quem chama não o tira de onde estava. */
export function parkVoice({ voiceId, uri, name, mime, durationMs }: DraftAttachment, serverId: string, session: string,
  owner: Pick<PendingDictation, 'transcript' | 'life'>, silent?: boolean): boolean {
  if (savePending([...all().filter((x) => x.id !== voiceId),
    { id: voiceId!, screen: chatScreen(serverId, session), serverId, uri, name, mime, durationMs, silent, ...owner }])) return true;
  forgetDictations([voiceId!]);
  return false;
}

export async function dictationFile({ id, uri, name, mime }: Pick<PendingDictation, 'id' | 'uri' | 'name' | 'mime'>): Promise<File> {
  const kept = dictationMemory.get(id);
  if (kept) return kept;
  const blob = await (await fetch(uri)).blob();
  return new File([blob], name, { type: mime });
}
