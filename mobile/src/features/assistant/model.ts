import { create } from 'zustand';
import {
  assistantBetaMachine, discoverAssistant, featuredApps, readsApp, type AssistantCard, type AssistantIntegration, type AssistantMessage,
  type AssistantPlace, type AssistantStatus, type Server,
} from '@hangar/core';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import type { AttachmentSlot } from '../attachments/composerAttachments';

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

/** A máquina aceitou o "Rodar agora": marca rodando até o evento dizer que acabou. Um evento que chegou durante o pedido
 *  (o registro já não é `seen`) já diz o estado e vale ele. */
export function markAssistantRunning(serverId: string, seen: AssistantLive | undefined): void {
  const byServer = useAssistantLive.getState().byServer;
  if (byServer[serverId] !== seen) return;
  useAssistantLive.setState({ byServer: { ...byServer, [serverId]: { openCards: seen?.openCards ?? 0, changes: seen?.changes ?? 0, running: true } } });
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

/** O rascunho do campo de uma máquina: `sending` vale para a conversa que remonta no meio do envio. */
export interface AssistantDraft { text: string; sending: boolean }
/** Os anexos do rascunho e o nome publicado de cada um (pela uri da cópia), que o envio reaproveita ao tentar de novo. */
export interface AssistantDraftFiles { slot: AttachmentSlot; published: Map<string, string> }

/** O último Assistente visto: reabrir a tela mostra a conversa que já tinha enquanto relê em segundo plano, sem esperar
 * todas as máquinas responderem. `chats`, `drafts` e `draftFiles` são por servidor: o rascunho sobrevive à conversa
 * que desmonta (carregando de novo, sair e voltar). */
export const useAssistantSnapshot = create<{
  place: AssistantPlace | null;
  chats: Record<string, { messages: AssistantMessage[]; hasMore: boolean }>;
  drafts: Record<string, AssistantDraft>;
  draftFiles: Map<string, AssistantDraftFiles>;
}>(() => ({ place: null, chats: {}, drafts: {}, draftFiles: new Map() }));

/** Esquece a conversa e o rascunho das máquinas removidas. As cópias dos anexos saem antes, por
 * `releaseAssistantDraftFiles`. */
export function forgetAssistantServers(ids: readonly string[]): void {
  useAssistantSnapshot.setState((s) => {
    const drop = <T,>(record: Record<string, T>) => Object.fromEntries(Object.entries(record).filter(([id]) => !ids.includes(id)));
    const draftFiles = new Map([...s.draftFiles].filter(([id]) => !ids.includes(id)));
    return { chats: drop(s.chats), drafts: drop(s.drafts), draftFiles };
  });
}

const EMPTY_DRAFT: AssistantDraft = { text: '', sending: false };
export const useAssistantDraft = (serverId: string) => useAssistantSnapshot((s) => s.drafts[serverId] ?? EMPTY_DRAFT);
export const assistantDraft = (serverId: string) => useAssistantSnapshot.getState().drafts[serverId] ?? EMPTY_DRAFT;
export function patchAssistantDraft(serverId: string, patch: Partial<AssistantDraft>): void {
  useAssistantSnapshot.setState((s) => ({ drafts: { ...s.drafts, [serverId]: { ...(s.drafts[serverId] ?? EMPTY_DRAFT), ...patch } } }));
}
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
  status.integrations.filter(readsApp).map((i) => i.name);

/** Os apps de destaque aparecem enquanto algum deles não estiver conectado. */
export const catalogApps = (status: AssistantStatus): AssistantIntegration[] => {
  const apps = featuredApps(status.integrations);
  return apps.some((i) => i.status !== 'connected') ? apps : [];
};

/** O teto no formato do idioma: "0,50" em português. */
export const formatBudget = (usd: number) => {
  const text = usd.toFixed(2);
  return getLocale() === 'en' ? text : text.replace('.', ',');
};
