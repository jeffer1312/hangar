import type { AssistantCard, AssistantFiltered, AssistantFilteredReason, AssistantPending, AssistantPendingKind, OpenAssistantCard } from './assistant';
import { errorText } from './errosApi';
import type { ReviewTarget } from './reviews';
import * as m from './paraglide/messages';
import { intlLocale } from './i18n';

/** O grupo da pendência no resumo: o tipo dela, ou o que ficaram de entregar ao dono. */
export type AssistantPendingSection = AssistantPendingKind | 'owed';
/** A ordem dos grupos no resumo da manhã. */
export const ASSISTANT_PENDING_SECTIONS: readonly AssistantPendingSection[] = ['waiting', 'promised', 'owed', 'hangar'];
export const assistantPendingSection = (p: AssistantPending): AssistantPendingSection => (p.owed ? 'owed' : p.kind);

/** As pendências que a mensagem cita, na ordem dela; a que o servidor não devolveu fica de fora. */
export const citedAssistantPendings = (ids: readonly string[], known: Readonly<Record<string, AssistantPending>>): AssistantPending[] =>
  ids.flatMap((id) => (known[id] ? [known[id]] : []));

/** Os grupos do resumo, na ordem de `ASSISTANT_PENDING_SECTIONS`, sem grupo vazio. */
export const groupAssistantPendings = (list: readonly AssistantPending[]) =>
  ASSISTANT_PENDING_SECTIONS.map((kind) => ({ kind, items: list.filter((p) => assistantPendingSection(p) === kind) })).filter((g) => g.items.length);

const DAY_MS = 86_400_000;
const localDay = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
/** Desde quando a entrega está atrasada: "era para ontem" com dia combinado, "há 3 dias" sem ele. `null` com data ilegível. */
export function assistantOwedWhen(p: Pick<AssistantPending, 'owed' | 'at'>, now = new Date()): string | null {
  const due = /^(\d{4})-(\d{2})-(\d{2})$/.exec(p.owed?.due ?? '');
  if (due) {
    const day = Date.UTC(Number(due[1]), Number(due[2]) - 1, Number(due[3]));
    if (localDay(now) - day === DAY_MS) return m.assistant_owed_due_yesterday();
    return m.assistant_owed_due({ date: new Intl.DateTimeFormat(intlLocale(), { day: '2-digit', month: '2-digit', timeZone: 'UTC' }).format(day) });
  }
  const at = new Date(p.at);
  if (Number.isNaN(at.getTime())) return null;
  const days = Math.max(1, Math.round((localDay(now) - localDay(at)) / DAY_MS));
  return days === 1 ? m.assistant_owed_days_one() : m.assistant_owed_days_many({ count: days });
}

/** Quantas pessoas diferentes devem entregas: a mesma pessoa com duas conta uma vez. */
export const assistantOwedPeople = (list: readonly AssistantPending[]) => new Set(list.map((p) => (p.who ?? p.id).trim().toLowerCase())).size;

/** O cartão ligado à pendência só conta aberto: o já usado não oferece a ação na linha. */
const openCard = (card: AssistantCard | undefined, type: AssistantCard['type']) => (card?.type === type && card.state === 'open' ? card : undefined);

export type AssistantPendingPill =
  | { kind: 'view' } | { kind: 'reply' } | { kind: 'charge' } | { kind: 'start'; card: AssistantCard } | { kind: 'session'; session: string };
/** A pílula da linha. Aberta: Cobrar (a entrega com a cobrança escrita), Ver (resposta e tarefa), Responder, Iniciar ou, no Hangar sem cartão, Abrir sessão. Em andamento
 * pela tarefa que o dono iniciou: Abrir sessão, porque o cartão dela não aparece mais solto na conversa. */
export function assistantPendingPill(p: AssistantPending, reply: AssistantCard | undefined, task: AssistantCard | undefined): AssistantPendingPill | null {
  if (p.state === 'working') {
    return task?.type === 'task' && task.state === 'started' && task.session ? { kind: 'session', session: task.session } : null;
  }
  if (p.state !== 'open') return null;
  const r = openCard(reply, 'action');
  const t = openCard(task, 'task');
  if (p.owed) return r ? { kind: 'charge' } : null;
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

const GITHUB_PR = /^https?:\/\/(github\.com)\/([^/]+\/[^/]+)\/pull\/(\d+)(?:[/?#]|$)/i;
const GITLAB_MR = /^https?:\/\/([^/]+)\/(.+?)\/-\/merge_requests\/(\d+)(?:[/?#]|$)/i;
/** O PR do GitHub ou o MR do GitLab que o link da pendência aponta. */
export function assistantPendingPr(p: Pick<AssistantPending, 'link'>): ReviewTarget | null {
  const found = p.link ? GITHUB_PR.exec(p.link) ?? GITLAB_MR.exec(p.link) : null;
  return found ? { host: found[1].toLowerCase(), repo: found[2], number: Number(found[3]) } : null;
}

/** Os grupos de "Esperando você", pela ação que o dono precisa fazer; `singles` é "Decidir um por um". */
export type AssistantInboxGroup = 'asks' | 'replies' | 'owed' | 'prs' | 'stale' | 'singles';
export type AssistantInbox = Record<AssistantInboxGroup, AssistantPending[]> & {
  /** Os cartões abertos que nenhuma pendência cita, aberta ou não. */
  loose: OpenAssistantCard[];
};

function inboxGroup(p: AssistantPending, reply: AssistantCard | undefined, task: AssistantCard | undefined): AssistantInboxGroup {
  if (p.stale) return 'stale';
  if (p.owed) return 'owed';
  if (assistantPendingPr(p)) return 'prs';
  // A sessão parada espera a resposta dela, não um rascunho: com escolha ou sem sugestão, o dono decide.
  if (p.ask) return p.ask.answers.length === 1 ? 'asks' : 'singles';
  // A promessa que também pode virar tarefa é escolha do dono, não um envio de lote.
  if (openCard(reply, 'action') && !(p.kind === 'promised' && openCard(task, 'task'))) return 'replies';
  return 'singles';
}

/** Cada pendência aberta em um grupo só, na ordem recebida. A mesma regra do desktop. `held`: o `held_cards` da lista. */
export function assistantInbox(pendings: readonly AssistantPending[], cards: readonly OpenAssistantCard[], held: readonly string[] = []): AssistantInbox {
  const byId = new Map(cards.map((x) => [x.card.id, x.card]));
  const card = (id: string | null) => (id ? byId.get(id) : undefined);
  const inbox: AssistantInbox = { asks: [], replies: [], owed: [], prs: [], stale: [], singles: [], loose: [] };
  for (const p of pendings) inbox[inboxGroup(p, card(p.reply_card), card(p.task_card))].push(p);
  const cited = new Set([...held, ...pendings.flatMap((p) => [p.reply_card, p.task_card])]);
  inbox.loose = cards.filter((x) => !cited.has(x.card.id));
  return inbox;
}

/** O erro de uma ação da lista. `uncertain`: a frase para o pedido sem resposta, que pode ter chegado. */
export const assistantInboxErrorText = (e: unknown, uncertain?: string): string =>
  (uncertain && typeof (e as { status?: unknown } | null)?.status !== 'number' ? uncertain : errorText(e));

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
