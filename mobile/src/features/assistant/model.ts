import { create } from 'zustand';
import type { AssistantCard, AssistantSettings } from '@hangar/core';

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

/** Próximo horário marcado depois de `now`. ponytail: usa o relógio do aparelho; máquina noutro fuso erra pelo fuso. */
export function nextRound(settings: Pick<AssistantSettings, 'times' | 'weekdays'>, now: Date): Date | null {
  const times = settings.times.filter((t) => TIME.test(t)).sort();
  for (let day = 0; day <= 7; day++) {
    const base = new Date(now.getFullYear(), now.getMonth(), now.getDate() + day);
    if (!settings.weekdays.includes(base.getDay())) continue;
    for (const t of times) {
      const [h, mm] = t.split(':').map(Number);
      const at = new Date(base.getFullYear(), base.getMonth(), base.getDate(), h, mm);
      if (at > now) return at;
    }
  }
  return null;
}

export const hhmm = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
export const errorCode = (e: unknown) => (e as { code?: unknown } | null)?.code;
export const errorStatus = (e: unknown) => (e as { status?: unknown } | null)?.status;
