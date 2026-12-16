import type { AssistantCard, AssistantFiltered, AssistantFilteredReason, AssistantPending, AssistantPendingKind } from './assistant';
import * as m from './paraglide/messages';

/** A ordem dos grupos no resumo da manhã. */
export const ASSISTANT_PENDING_KINDS: readonly AssistantPendingKind[] = ['waiting', 'promised', 'hangar'];

/** As pendências que a mensagem cita, na ordem dela; a que o servidor não devolveu fica de fora. */
export const citedAssistantPendings = (ids: readonly string[], known: Readonly<Record<string, AssistantPending>>): AssistantPending[] =>
  ids.flatMap((id) => (known[id] ? [known[id]] : []));

/** Os grupos do resumo, na ordem de `ASSISTANT_PENDING_KINDS`, sem grupo vazio. */
export const groupAssistantPendings = (list: readonly AssistantPending[]) =>
  ASSISTANT_PENDING_KINDS.map((kind) => ({ kind, items: list.filter((p) => p.kind === kind) })).filter((g) => g.items.length);

/** O cartão ligado à pendência só conta aberto: o já usado não oferece a ação na linha. */
const openCard = (card: AssistantCard | undefined, type: AssistantCard['type']) => (card?.type === type && card.state === 'open' ? card : undefined);

export type AssistantPendingPill =
  | { kind: 'view' } | { kind: 'reply' } | { kind: 'start'; card: AssistantCard } | { kind: 'session'; session: string };
/** A pílula da linha. Aberta: Ver (resposta e tarefa), Responder, Iniciar ou, no Hangar sem cartão, Abrir sessão. Em andamento
 * pela tarefa que o dono iniciou: Abrir sessão, porque o cartão dela não aparece mais solto na conversa. */
export function assistantPendingPill(p: AssistantPending, reply: AssistantCard | undefined, task: AssistantCard | undefined): AssistantPendingPill | null {
  if (p.state === 'working') {
    return task?.type === 'task' && task.state === 'started' && task.session ? { kind: 'session', session: task.session } : null;
  }
  if (p.state !== 'open') return null;
  const r = openCard(reply, 'action');
  const t = openCard(task, 'task');
  if (r && t) return { kind: 'view' };
  if (r) return { kind: 'reply' };
  if (t) return { kind: 'start', card: t };
  if (p.kind === 'hangar' && p.session && !p.reply_card && !p.task_card) return { kind: 'session', session: p.session };
  return null;
}

/** O estado à direita da linha quando não há pílula; `ok` é verde, o resto apagado. `when` formata a volta do adiamento. */
export function assistantPendingStatus(p: AssistantPending, when: (at: string) => string): { text: string; ok: boolean } | null {
  switch (p.state) {
    case 'working': return { text: m.assistant_pending_working(), ok: true };
    case 'resolved': return { text: m.assistant_pending_resolved(), ok: true };
    case 'snoozed': return { text: m.assistant_pending_snoozed({ when: p.snooze_until ? when(p.snooze_until) : '' }), ok: false };
    case 'dismissed': return { text: m.assistant_pending_dismissed(), ok: false };
    default: return null;
  }
}

const FILTERED: Record<AssistantFilteredReason, (p: { n: number }) => string> = {
  bot: m.assistant_pending_filtered_bot, fyi: m.assistant_pending_filtered_fyi, dismissed: m.assistant_pending_filtered_dismissed,
  other: m.assistant_pending_filtered_other,
};
/** "Deixei de fora 9 mensagens: 6 de bots, 2 só para saber." */
export function assistantFilteredText(list: readonly AssistantFiltered[]): string {
  const counts = new Map<AssistantFilteredReason, number>();
  for (const f of list) counts.set(f.reason, (counts.get(f.reason) ?? 0) + 1);
  const reasons = (Object.keys(FILTERED) as AssistantFilteredReason[])
    .flatMap((r) => (counts.get(r) ? [FILTERED[r]({ n: counts.get(r)! })] : [])).join(', ');
  return list.length === 1 ? m.assistant_pending_filtered_one({ reasons }) : m.assistant_pending_filtered({ n: list.length, reasons });
}
