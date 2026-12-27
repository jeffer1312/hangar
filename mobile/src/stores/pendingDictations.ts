import { z } from 'zod';
import { create } from 'zustand';
import { registrarDiag } from '@hangar/core';
import { prefs } from './prefs';
import type { DraftAttachment } from './drafts';

// Falas gravadas que não têm dono em outro lugar: as das telas sem sessão até virarem texto (na nova conversa, até a mensagem
// sair), a gravação em curso, e a apagada de uma conversa enquanto o Desfazer vale. Os arquivos são de `features/ditado/dictationAudio.ts`: este
// módulo é lido por testes que não carregam o sistema de arquivos.
const KEY = 'dictation.pending.v1';
const UNREADABLE_KEY = 'dictation.unreadable.v1';
/** Quanto tempo vale o Desfazer de um áudio apagado. */
export const DISCARD_UNDO_MS = 5000;

const itemSchema = z.object({
  id: z.string().min(1),
  /** A tela que mostra o áudio; o de uma não aparece em outra. */
  screen: z.string().min(1),
  /** Máquina e estilo escolhidos na hora de falar. */
  serverId: z.string(),
  estilo: z.string().optional(),
  uri: z.string().min(1),
  name: z.string().min(1),
  mime: z.string().min(1),
  durationMs: z.number().nonnegative().optional(),
  /** A transcrição não achou fala: fica guardado, mas não vai sozinho na mensagem. */
  silent: z.boolean().optional(),
  /** O texto já está no campo: o áudio fica para ouvir e tirar até a mensagem sair, e não vai nela como anexo. */
  delivered: z.boolean().optional(),
  /** Gravação em curso: fica escondida até acabar ou até o app reabrir. */
  recording: z.boolean().optional(),
  /** De qual conversa é, nas telas de sessão: o nome dela pode passar a ser de outra. */
  transcript: z.string().min(1).nullable().optional(),
  life: z.string().min(1).optional(),
});
export type PendingDictation = z.infer<typeof itemSchema>;
export type DictationScreen = 'create' | 'assistant' | 'bench';
export const chatScreen = (serverId: string, name: string) => `chat:${serverId}::${name}`;

/** Começa pela hora da gravação, que ordena a linha. `from` mantém a hora de outro id: a resposta atrasada de uma tentativa
 *  apagada não acha a nova. */
export const newDictationId = (from?: string) => `${from?.split('-')[0] ?? Date.now()}-${Math.random().toString(36).slice(2)}`;

export const reportPending = (codigo: string, nivel: 'aviso' | 'erro', e?: unknown) =>
  registrarDiag({ evento: 'dictation.recording_failed', nivel, codigo, detalhe: e instanceof Error ? e.message : undefined });

function load(): { items: PendingDictation[]; damaged: boolean } {
  let raw: string | undefined;
  let entries: unknown[] = [];
  let damaged = false;
  try {
    raw = prefs.getString(KEY);
    const stored: unknown = raw ? JSON.parse(raw) : [];
    entries = Array.isArray(stored) ? stored : [stored];
  } catch { damaged = true; }
  const items = entries.flatMap((entry) => itemSchema.safeParse(entry).data ?? []);
  damaged ||= items.length < entries.length;
  if (damaged) {
    reportPending('pending_unreadable', 'erro');
    // A próxima gravação passa por cima da chave: o que havia nela fica nesta outra.
    try { if (raw) prefs.set(UNREADABLE_KEY, raw); } catch (e) { reportPending('pending_not_stored', 'erro', e); }
  }
  return { items, damaged };
}

interface State {
  items: PendingDictation[];
  /** Em transcrição ou presos à criação de uma sessão. Só em memória: o app que morre no meio volta com o áudio pendente. */
  busy: ReadonlySet<string>;
  /** Apagados com o Desfazer valendo, e desde quando. Só em memória: o app que fecha nesse intervalo devolve o áudio. */
  discarded: ReadonlyMap<string, number>;
  /** O registro guardado não pôde ser lido inteiro: há arquivo sem dono na pasta. */
  damaged: boolean;
  /** A última mudança não foi ao disco. */
  unsaved: boolean;
}
const fresh = (): State => ({ ...load(), busy: new Set(), discarded: new Map(), unsaved: false });
export const usePendingDictations = create<State>(fresh);
/** O áudio já lido nesta execução, para não reler o arquivo. */
export const dictationMemory = new Map<string, File>();

/** Falso = a lista só existe na memória. */
export function savePending(items: PendingDictation[]): boolean {
  let unsaved = false;
  try { prefs.set(KEY, JSON.stringify(items)); } catch (e) {
    unsaved = true;
    reportPending('pending_not_stored', 'erro', e);
  }
  usePendingDictations.setState({ items, unsaved });
  return !unsaved;
}

export function setDictationBusy(ids: readonly string[], active: boolean): void {
  const busy = new Set(usePendingDictations.getState().busy);
  for (const id of ids) if (active) busy.add(id); else busy.delete(id);
  usePendingDictations.setState({ busy });
}

/** Tira do registro sem tocar no arquivo: ele foi apagado, ou passou a ser do rascunho de uma conversa. */
export function forgetDictations(ids: readonly string[]): void {
  const { items, discarded } = usePendingDictations.getState();
  if (items.some((x) => ids.includes(x.id))) savePending(items.filter((x) => !ids.includes(x.id)));
  setDictationBusy(ids, false);
  usePendingDictations.setState({ discarded: new Map([...discarded].filter(([id]) => !ids.includes(id))) });
  for (const id of ids) dictationMemory.delete(id);
}

/** Os que esperam nesta tela, do mais antigo ao mais novo. */
export const waitingDictations = ({ items, busy, discarded }: State, screen: string) =>
  items.filter((x) => x.screen === screen && !x.recording && !x.delivered && !busy.has(x.id) && !discarded.has(x.id));

/** Os áudios desta tela cujo texto já está no campo. */
export const deliveredDictations = ({ items }: Pick<State, 'items'>, screen: string) => items.filter((x) => x.screen === screen && x.delivered);

/** O último apagado desta tela que o Desfazer ainda traz de volta. */
export const lastDiscarded = ({ items, discarded }: State, screen: string): PendingDictation | undefined =>
  items.filter((x) => x.screen === screen && discarded.has(x.id)).sort((a, b) => discarded.get(a.id)! - discarded.get(b.id)!).pop();

export const dictationAttachment = ({ id, uri, name, mime, durationMs }: PendingDictation): DraftAttachment =>
  ({ uri, name, mime, kind: 'file', voiceId: id, durationMs });

/** Este registro, um rascunho, um ditado, uma criação ou o que veio do Compartilhar ainda apontam para o arquivo. O nome basta: ele é único na pasta do app. */
export function fileIsHeld(uri: string): boolean {
  const name = uri.slice(uri.lastIndexOf('/') + 1);
  return usePendingDictations.getState().items.some((x) => x.uri.endsWith(`/${name}`)) || prefs.getAllKeys().some((key) => /^(draft|create\.attempt|sharedIntake)\.v1/.test(key) && !!prefs.getString(key)?.includes(name));
}

export const _reloadPendingForTests = (): void => { dictationMemory.clear(); usePendingDictations.setState(fresh()); };
