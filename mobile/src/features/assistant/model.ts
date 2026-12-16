import { create } from 'zustand';
import {
  assistantBetaMachine, discoverAssistant, type AssistantCard, type AssistantIntegration, type AssistantMessage, type AssistantPlace, type AssistantStatus,
  type Server,
} from '@hangar/core';
import { getLocale } from '@hangar/core/src/paraglide/runtime';

/** Evento `assistant` da lista de cada servidor: cartões abertos, quantas vezes a conversa mudou e se a rodada roda. */
export interface AssistantLive { openCards: number; changes: number; running: boolean }
export const useAssistantLive = create<{ byServer: Record<string, AssistantLive> }>(() => ({ byServer: {} }));

/** Frame torto ou repetido mantém o último. */
export function applyAssistantEvent(serverId: string, data: string): void {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return; }
  const { open_cards: open, messages_changed: changed, running } = (raw ?? {}) as { open_cards?: unknown; messages_changed?: unknown; running?: unknown };
  if (typeof open !== 'number' || !Number.isFinite(open)) return;
  const prev = useAssistantLive.getState().byServer[serverId];
  const next = { openCards: Math.max(0, open), changes: (prev?.changes ?? 0) + (changed === true ? 1 : 0), running: running === true };
  if (prev && prev.openCards === next.openCards && prev.changes === next.changes && prev.running === next.running) return;
  useAssistantLive.setState((s) => ({ byServer: { ...s.byServer, [serverId]: next } }));
}

/** O Beta da máquina do Assistente (ou da ativa): desligado, o botão, a tela e a abertura não aparecem. `owner` é o id do
 * servidor dono, `null` sem nenhum ativo. */
export const useAssistantBeta = create<{ beta: boolean; owner: string | null }>(() => ({ beta: false, owner: null }));

/** Relê o Beta; sem resposta fica o último valor lido. Servidor sem o campo conta como fora do Beta. */
export async function refreshAssistantBeta(servers: readonly Server[], activeId: string | null): Promise<boolean> {
  try {
    const found = await discoverAssistant(servers);
    const beta = assistantBetaMachine(found, activeId)?.status.settings.beta === true;
    useAssistantBeta.setState({ beta, owner: found.owner?.server.id ?? null });
    return beta;
  } catch { return useAssistantBeta.getState().beta; }
}

/** O Assistente roda numa máquina só: conta só a dona, e uma que deixou de ser pode ainda ter cartões abertos. */
export const ownerOpenCards = (byServer: Record<string, AssistantLive>, owner: string | null) =>
  (owner ? byServer[owner]?.openCards ?? 0 : 0);

/** O último Assistente visto: reabrir a tela mostra a conversa que já tinha enquanto relê em segundo plano, sem esperar
 * todas as máquinas responderem. `chats` é por servidor. */
export const useAssistantSnapshot = create<{ place: AssistantPlace | null; chats: Record<string, { messages: AssistantMessage[]; hasMore: boolean }> }>(
  () => ({ place: null, chats: {} }));

// O cartão do Iniciar vai até a tela de criação por aqui: callback e objeto não cabem nos parâmetros da rota.
let pendingStart: { serverId: string; card: AssistantCard } | null = null;
export const setPendingStart = (value: { serverId: string; card: AssistantCard }) => { pendingStart = value; };
export const peekPendingStart = () => pendingStart;
export const clearPendingStart = () => { pendingStart = null; };

export const hhmm = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
export const errorCode = (e: unknown) => (e as { code?: unknown } | null)?.code;
export const errorStatus = (e: unknown) => (e as { status?: unknown } | null)?.status;

/** Nomes das integrações conectadas que o Assistente lê. */
export const readingNames = (status: AssistantStatus): string[] =>
  status.integrations.filter((i) => i.status === 'connected' && i.readable).map((i) => i.name);

/** Os apps do catálogo (com logo) aparecem enquanto algum deles não estiver conectado. */
export const catalogApps = (status: AssistantStatus): AssistantIntegration[] => {
  const apps = status.integrations.filter((i) => i.logo);
  return apps.some((i) => i.status !== 'connected') ? apps : [];
};

/** O teto no formato do idioma: "0,50" em português. */
export const formatBudget = (usd: number) => {
  const text = usd.toFixed(2);
  return getLocale() === 'en' ? text : text.replace('.', ',');
};
