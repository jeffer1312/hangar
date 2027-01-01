import { AppState } from 'react-native';
import { create } from 'zustand';
import {
  answerAssistantPending, approveAssistantCard, approveTimeout, assistantDraftText, assistantInboxErrorText, resolveAssistantPending,
  reviewActionErrorText, reviewActionForServer, snoozeAssistantPending,
  type AggSession, type AssistantCard, type AssistantPending, type ReviewTarget, type Server,
} from '@hangar/core';
import { useSessions } from '../../stores/sessions';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { mergeAssistantPendings } from './model';
import { splitSessionRef } from './suggestion';
import { UNDO_MS } from './UndoToast';
import * as m from '@hangar/core/src/paraglide/messages';

export type InboxKind = 'answers' | 'messages' | 'clear' | 'snooze';
/** O que esta tela fez com a pendência. O erro vale para a versão dela que o recebeu: a pendência que mudou volta limpa.
 * `merge`: o erro é do merge, e o PR relido pode desmenti-lo. */
export type InboxRow =
  | { phase: 'waiting'; kind: InboxKind }
  | { phase: 'merging' | 'merged' | 'gone' }
  | { phase: 'error'; text: string; updatedAt: string; merge?: boolean };
/** `run` devolve o motivo quando o servidor respondeu que não saiu, e lança quando o pedido falhou. `uncertain`: a frase
 * para o pedido sem resposta. */
interface InboxItem { pending: AssistantPending; run: () => Promise<string | null>; uncertain?: string }
export interface InboxBatch { id: number; at: number; serverId: string; kind: InboxKind; items: InboxItem[] }
type Rows = Record<string, InboxRow>;
/** `seen`: a sessão que pergunta como estava no toque; a que andou, ou perguntou outra coisa, não é mais a que a pessoa decidiu. */
export interface Decided { session: string; seen: readonly AggSession[] }

/** Fora da folha, por servidor: fechar no meio do envio não perde o andamento nem o erro. */
export const useInbox = create<{
  rows: Record<string, Rows>;
  /** As levas que ainda dá para desfazer. */
  batches: InboxBatch[];
  /** Sobe a cada leva terminada: a lista aberta relê. */
  settled: Record<string, number>;
  /** Quantas levas de cada servidor estão saindo: a lista só relê no fim delas. */
  sending: Record<string, number>;
  /** A outra resposta ou a cobrança que o dono escreveu, por `writtenKey`: fica até sair, com a linha fora da tela ou a folha
   * fechada. `reply`: a pergunta (`ask.reply`) ou o cartão da cobrança para o qual ele escreve. */
  written: Record<string, { text: string; reply: string }>;
  /** As perguntas de sessão que a pessoa respondeu, adiou ou tirou neste aparelho, por servidor e pendência. */
  decided: Record<string, Record<string, Decided>>;
  /** As pendências com a linha à vista em cada lista na tela; a falha das outras vira aviso do app. */
  shown: readonly { serverId: string; ids: ReadonlySet<string> }[];
}>(() => ({ rows: {}, batches: [], settled: {}, sending: {}, written: {}, decided: {}, shown: [] }));

const timers = new Map<number, ReturnType<typeof setTimeout>>();
let lastBatch = 0;

function setRows(serverId: string, ids: readonly string[], row: InboxRow | null): void {
  useInbox.setState((s) => {
    const rows = { ...s.rows[serverId] };
    for (const id of ids) if (row) rows[id] = row; else delete rows[id];
    return { rows: { ...s.rows, [serverId]: rows } };
  });
}

/** Guarda o que a pessoa acabou de decidir; com `on` falso, desfaz: a decisão não valeu. */
export const decide = (serverId: string, pendings: readonly AssistantPending[], on: boolean) => useInbox.setState((s) => {
  const decided = { ...s.decided[serverId] };
  for (const { id, ask } of pendings) {
    if (!on) delete decided[id];
    else if (ask) decided[id] = { session: ask.session, seen: useSessions.getState().rows.filter((row) => row.name === splitSessionRef(ask.session).name) };
  }
  return { decided: { ...s.decided, [serverId]: decided } };
});

const bumped = (counts: Record<string, number>, serverId: string, by = 1) => ({ ...counts, [serverId]: (counts[serverId] ?? 0) + by });
export const refreshInbox = (serverId: string) =>
  useInbox.setState((s) => ({ settled: bumped(s.settled, serverId) }));

/** As que saíram e a lista ainda pode trazer: lidas antes de reler e esquecidas depois, para a reaberta voltar a aparecer. */
export const goneRows = (serverId: string) =>
  Object.entries(useInbox.getState().rows[serverId] ?? {}).filter(([, row]) => row.phase === 'gone').map(([id]) => id);
export const forgetRows = (serverId: string, ids: readonly string[]) => { if (ids.length) setRows(serverId, ids, null); };

export const writtenKey = (serverId: string, id: string) => `${serverId}:${id}`;
export const writeAnswer = (serverId: string, id: string, next: { text: string; reply: string } | null) => useInbox.setState((s) => {
  const { [writtenKey(serverId, id)]: _, ...rest } = s.written;
  return { written: next ? { ...rest, [writtenKey(serverId, id)]: next } : rest };
});

/** Responde à pergunta que está em `pending` agora, no toque: a que chegar durante o prazo não herda a resposta. */
export const answerItem = (server: Server, pending: AssistantPending, text: string): InboxItem => {
  const { reply } = pending.ask!;
  return {
    pending, uncertain: m.assistant_inbox_err_uncertain(),
    run: async () => {
      mergeAssistantPendings(server.id, [await answerAssistantPending(server, pending.id, text, reply)]);
      writeAnswer(server.id, pending.id, null);
      return null;
    },
  };
};
export const replyItem = (server: Server, pending: AssistantPending, cardId: string, text?: string): InboxItem => ({
  pending, uncertain: m.assistant_send_uncertain(),
  run: async () => {
    const card = await approveAssistantCard(server, cardId, text, approveTimeout(pending.source));
    return card.state === 'sent' ? null
      : card.state === 'uncertain' ? card.error ?? m.assistant_state_uncertain() : m.assistant_state_failed({ error: card.error ?? '' });
  },
});
/** A cobrança com o texto da tela; `text` nulo: o cartão não tem campo editável e sai como está. */
const chargeItem = (server: Server, pending: AssistantPending, card: Extract<AssistantCard, { type: 'action' }>, text: string | null): InboxItem => {
  // Mesmo sem mudança: outro aparelho pode trocar o cartão no prazo do Desfazer, e sai o que ele leu aqui.
  const send = replyItem(server, pending, card.id, text ?? undefined);
  return {
    ...send,
    run: async () => {
      const problem = await send.run();
      if (problem === null) writeAnswer(server.id, pending.id, null);
      return problem;
    },
  };
};
/** Envia a cobrança com o texto do campo. Se a mensagem trocou enquanto o dono escrevia, avisa na linha e só o toque seguinte envia a nova. */
export function sendCharge(server: Server, pending: AssistantPending, card: Extract<AssistantCard, { type: 'action' }>): void {
  const written = useInbox.getState().written[writtenKey(server.id, pending.id)];
  if (!free(server.id, pending.id)) return;
  if (written && written.reply !== card.id) {
    writeAnswer(server.id, pending.id, null);
    fail(server.id, pending, m.assistant_owed_moved());
    return;
  }
  queueInbox(server.id, 'messages', [chargeItem(server, pending, card, written?.text.trim() ?? assistantDraftText(card)?.trim() ?? null)]);
}
export const clearItem = (server: Server, pending: AssistantPending): InboxItem => ({
  pending,
  run: async () => {
    mergeAssistantPendings(server.id, [await resolveAssistantPending(server, pending.id)]);
    // A pendência que reabrir não volta com o texto da vez passada.
    writeAnswer(server.id, pending.id, null);
    return null;
  },
});

/** "Lembrar amanhã". */
export const snoozeItem = (server: Server, pending: AssistantPending): InboxItem => ({
  pending, run: async () => { mergeAssistantPendings(server.id, [await snoozeAssistantPending(server, pending.id, 'tomorrow')]); return null; },
});

const free = (serverId: string, id: string) => (useInbox.getState().rows[serverId]?.[id]?.phase ?? 'error') === 'error';

let watching = false;
/** Em segundo plano o relógio do app para: o que esperava o prazo sai antes. */
function sendBeforeSleep(): void {
  if (watching) return;
  watching = true;
  AppState.addEventListener('change', (next) => {
    if (next === 'background') for (const batch of useInbox.getState().batches) void sendBatch(batch.id);
  });
}

/** Segura a leva por `UNDO_MS`, o tempo do Desfazer, e então envia; fechar a folha não muda o prazo. */
export function queueInbox(serverId: string, kind: InboxKind, wanted: readonly InboxItem[]): void {
  const items = wanted.filter((x) => free(serverId, x.pending.id));
  if (!items.length) return;
  sendBeforeSleep();
  haptic.selection();
  const id = ++lastBatch;
  setRows(serverId, items.map((x) => x.pending.id), { phase: 'waiting', kind });
  if (kind !== 'messages') decide(serverId, items.map((x) => x.pending), true);
  useInbox.setState((s) => ({ batches: [...s.batches, { id, at: Date.now(), serverId, kind, items }] }));
  timers.set(id, setTimeout(() => void sendBatch(id), UNDO_MS));
}

function takeBatch(id: number): InboxBatch | null {
  const batch = useInbox.getState().batches.find((b) => b.id === id);
  clearTimeout(timers.get(id));
  timers.delete(id);
  if (!batch) return null;
  useInbox.setState((s) => ({ batches: s.batches.filter((b) => b.id !== id) }));
  return batch;
}

export function undoInbox(id: number): void {
  const batch = takeBatch(id);
  if (!batch) return;
  setRows(batch.serverId, batch.items.map((x) => x.pending.id), null);
  decide(batch.serverId, batch.items.map((x) => x.pending), false);
}

function fail(serverId: string, pending: AssistantPending, text: string, merge = false): void {
  setRows(serverId, [pending.id], { phase: 'error', text, updatedAt: pending.updated_at, merge });
  decide(serverId, [pending], false);
  if (useInbox.getState().shown.some((list) => list.serverId === serverId && list.ids.has(pending.id))) haptic.error();
  else toast.erro(`${pending.title}: ${text}`);
}

/** Envia a outra resposta. Se a pergunta trocou enquanto o dono escrevia, avisa na linha e só o toque seguinte envia. */
export function sendWritten(server: Server, pending: AssistantPending): void {
  const written = useInbox.getState().written[writtenKey(server.id, pending.id)];
  const reply = pending.ask?.reply;
  if (!written?.text.trim() || reply === undefined || !free(server.id, pending.id)) return;
  if (written.reply !== reply) {
    writeAnswer(server.id, pending.id, { ...written, reply });
    fail(server.id, pending, m.assistant_inbox_err_moved());
    return;
  }
  queueInbox(server.id, 'answers', [answerItem(server, pending, written.text.trim())]);
}

async function sendBatch(id: number): Promise<void> {
  const batch = takeBatch(id);
  if (!batch) return;
  const { serverId, items } = batch;
  useInbox.setState((s) => ({ sending: bumped(s.sending, serverId) }));
  let sent = 0;
  // Uma por uma: a que falha volta com o motivo dela e as outras seguem.
  for (const { pending, run, uncertain } of items) {
    const problem = await run().catch((e: unknown) => assistantInboxErrorText(e, uncertain));
    if (problem === null) { sent++; setRows(serverId, [pending.id], { phase: 'gone' }); }
    else fail(serverId, pending, problem);
  }
  if (sent === items.length) haptic.success();
  useInbox.setState((s) => ({ sending: bumped(s.sending, serverId, -1), settled: bumped(s.settled, serverId) }));
}

export const mergeFailed = (row: InboxRow | undefined) => row?.phase === 'error' && !!row.merge;
export function forgetMergeError(serverId: string, id: string): void {
  if (mergeFailed(useInbox.getState().rows[serverId]?.[id])) setRows(serverId, [id], null);
}

/** Mescla o PR, já confirmado na linha, e fecha a pendência dele. */
export async function mergeInboxPr(server: Server, pending: AssistantPending, target: ReviewTarget): Promise<void> {
  if (!free(server.id, pending.id)) return;
  setRows(server.id, [pending.id], { phase: 'merging' });
  try {
    await reviewActionForServer(server, target, 'merge');
    setRows(server.id, [pending.id], { phase: 'merged' });
    haptic.success();
  } catch (e) {
    fail(server.id, pending, reviewActionErrorText(e), true);
    return;
  }
  const problem = await clearItem(server, pending).run().catch((e: unknown) => assistantInboxErrorText(e));
  if (problem === null) setRows(server.id, [pending.id], { phase: 'gone' });
  else fail(server.id, pending, problem);
  refreshInbox(server.id);
}
