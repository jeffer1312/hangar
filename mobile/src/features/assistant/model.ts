import { create } from 'zustand';
import type { AssistantCard, AssistantMessage, AssistantStatus } from '@hangar/core';
import { getLocale } from '@hangar/core/src/paraglide/runtime';

/** Evento `assistant` da lista de cada servidor: cartões abertos e quantas vezes a conversa mudou. */
export interface AssistantLive { openCards: number; changes: number }
export const useAssistantLive = create<{ byServer: Record<string, AssistantLive> }>(() => ({ byServer: {} }));

/** Frame torto ou repetido mantém o último. */
export function applyAssistantEvent(serverId: string, data: string): void {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return; }
  const { open_cards: open, messages_changed: changed } = (raw ?? {}) as { open_cards?: unknown; messages_changed?: unknown };
  if (typeof open !== 'number' || !Number.isFinite(open)) return;
  const prev = useAssistantLive.getState().byServer[serverId];
  const next = { openCards: Math.max(0, open), changes: (prev?.changes ?? 0) + (changed === true ? 1 : 0) };
  if (prev && prev.openCards === next.openCards && prev.changes === next.changes) return;
  useAssistantLive.setState((s) => ({ byServer: { ...s.byServer, [serverId]: next } }));
}

/** O Assistente roda numa máquina só: a soma é a contagem da dona. */
export const openCardsTotal = (byServer: Record<string, AssistantLive>) =>
  Object.values(byServer).reduce((sum, live) => sum + live.openCards, 0);

// O cartão do Iniciar vai até a tela de criação por aqui: callback e objeto não cabem nos parâmetros da rota.
let pendingStart: { serverId: string; card: AssistantCard } | null = null;
export const setPendingStart = (value: { serverId: string; card: AssistantCard }) => { pendingStart = value; };
export const peekPendingStart = () => pendingStart;
export const clearPendingStart = () => { pendingStart = null; };

const TIME = /^([01]\d|2[0-3]):[0-5]\d$/;
/** "08:00, 14:00" → ["08:00","14:00"]; qualquer horário inválido (ou nenhum) devolve null. */
export function parseTimes(text: string): string[] | null {
  const parts = text.split(/[,;\s]+/).filter(Boolean);
  if (!parts.length || !parts.every((t) => TIME.test(t))) return null;
  return [...new Set(parts)].sort();
}

export const hhmm = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
export const errorCode = (e: unknown) => (e as { code?: unknown } | null)?.code;
export const errorStatus = (e: unknown) => (e as { status?: unknown } | null)?.status;

/** Campos do contrato que o core ainda não tipa: o servidor antigo não os manda. */
export type AssistantLogo = 'gmail' | 'googlecalendar' | 'slack';
export interface AssistantIntegration {
  id: string; name: string; logo: AssistantLogo | null;
  status: 'connected' | 'auth_required' | 'disabled' | 'error' | 'not_connected'; readable: boolean;
}
export type AssistantStatusView = AssistantStatus & { next_run_at?: string | null; integrations?: AssistantIntegration[] };
export type AssistantMessageView = AssistantMessage & { summary?: boolean };

/** Nomes das integrações conectadas que o Assistente lê; `null` quando o servidor não manda a lista. */
export const readingNames = (status: AssistantStatusView): string[] | null =>
  status.integrations ? status.integrations.filter((i) => i.status === 'connected' && i.readable).map((i) => i.name) : null;

/** Os apps do catálogo (com logo) aparecem enquanto algum deles não estiver conectado. */
export const catalogApps = (status: AssistantStatusView): AssistantIntegration[] => {
  const apps = (status.integrations ?? []).filter((i) => i.logo);
  return apps.some((i) => i.status !== 'connected') ? apps : [];
};

/** O teto no formato do idioma: "0,50" em português. */
export const formatBudget = (usd: number) => {
  const text = usd.toFixed(2);
  return getLocale() === 'en' ? text : text.replace('.', ',');
};

/** Texto da mensagem partido nos links de cartão (`[título](assistant-card:id)`): o resto continua markdown. */
export type MessagePiece =
  | { kind: 'markdown'; text: string }
  | { kind: 'card'; id: string; title: string; bullet: boolean }
  | { kind: 'why'; text: string };
const CARD_LINK = /\[([^\]\n]+)\]\(assistant-card:([^)\s]+)\)/g;
const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])\s+/;

export const hasCardLinks = (text: string) => text.includes('](assistant-card:');

export function cardLinkIds(text: string): string[] {
  return [...text.matchAll(CARD_LINK)].map((x) => x[2]);
}

export function splitCardLinks(text: string): MessagePiece[] {
  const out: MessagePiece[] = [];
  let buffer: string[] = [];
  let afterCard = false;
  const flush = () => {
    const chunk = buffer.join('\n').trim();
    if (chunk) out.push({ kind: 'markdown', text: chunk });
    buffer = [];
  };
  for (const line of text.split('\n')) {
    const links = [...line.matchAll(CARD_LINK)];
    if (!links.length) {
      // A linha logo abaixo do item é o motivo dele, até a linha vazia ou o próximo item.
      if (afterCard && line.trim() && !LIST_ITEM.test(line)) { out.push({ kind: 'why', text: line.trim() }); continue; }
      afterCard = false;
      buffer.push(line);
      continue;
    }
    flush();
    const bullet = LIST_ITEM.test(line);
    let rest = line.replace(LIST_ITEM, '');
    for (const link of rest.matchAll(CARD_LINK)) {
      const at = rest.indexOf(link[0]);
      const before = rest.slice(0, at).trim();
      if (before) out.push({ kind: 'markdown', text: before });
      out.push({ kind: 'card', id: link[2], title: link[1], bullet: bullet && !before });
      rest = rest.slice(at + link[0].length);
    }
    if (rest.trim()) out.push({ kind: 'why', text: rest.trim() });
    afterCard = true;
  }
  flush();
  return out;
}
