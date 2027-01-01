import { create } from 'zustand';
import {
  assistantBetaMachine, discoverAssistant, featuredApps, readsApp, type AssistantIntegration, type AssistantMessage,
  type AssistantPending, type AssistantPlace, type AssistantSessionMention, type AssistantStatus, type Server,
} from '@hangar/core';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import { prefs } from '../../stores/prefs';
import type { AttachmentSlot } from '../attachments/composerAttachments';

/** Evento `assistant` da lista de cada servidor: cartões abertos, cartões e pendências ainda não vistos (`unseenCards`), o que
 * espera o dono (`inbox`; ausente em servidor antigo), quantas vezes a conversa mudou, se a rodada roda, a revisão das pendências, o que a rodada lê agora e a marca da
 * aparência (`lookRev`), que só diz que ela mudou. */
export interface AssistantLive {
  openCards: number; unseenCards?: number; inbox?: number; changes: number; running: boolean; pendingsRev: number; reading?: string | null; lookRev?: string;
}
export const useAssistantLive = create<{ byServer: Record<string, AssistantLive> }>(() => ({ byServer: {} }));

/** Frame torto ou repetido mantém o último. */
export function applyAssistantEvent(serverId: string, data: string): void {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return; }
  const { open_cards: open, unseen_cards: unseen, messages_changed: changed, running, pendings_rev: rev, reading, inbox, look_rev: lookRev } = (raw ?? {}) as {
    open_cards?: unknown; unseen_cards?: unknown; messages_changed?: unknown; running?: unknown; pendings_rev?: unknown; reading?: unknown;
    inbox?: unknown; look_rev?: unknown;
  };
  if (typeof open !== 'number' || !Number.isFinite(open)) return;
  const prev = useAssistantLive.getState().byServer[serverId];
  const unseenCards = typeof unseen === 'number' && Number.isFinite(unseen) ? Math.max(0, unseen) : undefined;
  const next: AssistantLive = {
    openCards: Math.max(0, open),
    unseenCards,
    inbox: typeof inbox === 'number' && Number.isFinite(inbox) ? Math.max(0, inbox) : undefined,
    changes: (prev?.changes ?? 0) + (changed === true ? 1 : 0),
    running: running === true,
    pendingsRev: typeof rev === 'number' && Number.isFinite(rev) ? rev : 0,
    reading: typeof reading === 'string' && reading ? reading : null,
    ...(typeof lookRev === 'string' ? { lookRev } : {}),
  };
  if (prev && prev.openCards === next.openCards && prev.unseenCards === next.unseenCards && prev.inbox === next.inbox && prev.changes === next.changes
    && prev.running === next.running && prev.pendingsRev === next.pendingsRev && (prev.reading ?? null) === next.reading
    && prev.lookRev === next.lookRev) return;
  useAssistantLive.setState((s) => ({ byServer: { ...s.byServer, [serverId]: next } }));
}

/** Atualiza localmente `openCards`/`unseenCards` após `POST /seen` ou descarte/restauração em lote. */
export function setAssistantCounts(serverId: string, openCards: number, unseenCards: number): void {
  useAssistantLive.setState((s) => {
    const prev = s.byServer[serverId];
    return {
      byServer: {
        ...s.byServer,
        [serverId]: {
          openCards: Math.max(0, openCards),
          unseenCards: Math.max(0, unseenCards),
          inbox: prev?.inbox,
          changes: prev?.changes ?? 0,
          running: prev?.running ?? false,
          pendingsRev: prev?.pendingsRev ?? 0,
          reading: prev?.reading ?? null,
          lookRev: prev?.lookRev,
        },
      },
    };
  });
}

/** A máquina aceitou o "Rodar agora": marca rodando até o evento dizer que acabou. Um evento que chegou durante o pedido
 *  (o registro já não é `seen`) já diz o estado e vale ele. */
export function markAssistantRunning(serverId: string, seen: AssistantLive | undefined): void {
  const byServer = useAssistantLive.getState().byServer;
  if (byServer[serverId] !== seen) return;
  useAssistantLive.setState({
    byServer: {
      ...byServer,
      [serverId]: {
        ...(seen ?? { openCards: 0, changes: 0, pendingsRev: 0 }),
        running: true,
      },
    },
  });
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

/** Cartões e pendências não vistos da dona para o badge do topo: o Assistente roda numa máquina só, e uma que deixou de ser a dona
 * pode ainda ter cartões abertos. Servidor antigo sem `unseenCards` cai em `openCards`. */
export const ownerUnseenCards = (byServer: Record<string, AssistantLive>, owner: string | null) => {
  if (!owner) return 0;
  const entry = byServer[owner];
  if (!entry) return 0;
  return entry.unseenCards !== undefined ? entry.unseenCards : entry.openCards;
};

/** O rascunho do campo de uma máquina: `sending` vale para a conversa que remonta no meio do envio. */
export interface AssistantDraft { text: string; mentions: AssistantSessionMention[]; sending: boolean }
const EMPTY_DRAFT: AssistantDraft = { text: '', mentions: [], sending: false };
/** Os anexos do rascunho e o nome publicado de cada um (pela uri da cópia), que o envio reaproveita ao tentar de novo. */
export interface AssistantDraftFiles { slot: AttachmentSlot; published: Map<string, string> }

// O texto fica em disco, porque o ditado apaga o áudio contando com ele, e as menções vão junto: sem elas o @ perde o destino. Os
// anexos vivem com o app.
const DRAFTS_KEY = 'assistant.drafts.v1';
const isMention = (value: unknown): value is AssistantSessionMention => {
  const mention = value as Partial<AssistantSessionMention> | null;
  return [mention?.token, mention?.target, mention?.name].every((part) => typeof part === 'string');
};
function storedDrafts(): Record<string, AssistantDraft> {
  try {
    const stored: Record<string, { text?: unknown; mentions?: unknown } | null> = JSON.parse(prefs.getString(DRAFTS_KEY) ?? '{}');
    return Object.fromEntries(Object.entries(stored).flatMap(([id, draft]) => (typeof draft?.text === 'string'
      ? [[id, { ...EMPTY_DRAFT, text: draft.text, mentions: Array.isArray(draft.mentions) ? draft.mentions.filter(isMention) : [] }]] : [])));
  } catch { return {}; }
}

/** O último Assistente visto: reabrir a tela mostra a conversa que já tinha enquanto relê em segundo plano, sem esperar
 * todas as máquinas responderem. `chats`, `drafts` e `draftFiles` são por servidor: o rascunho sobrevive à conversa
 * que desmonta (carregando de novo, sair e voltar). */
export const useAssistantSnapshot = create<{
  place: AssistantPlace | null;
  chats: Record<string, { messages: AssistantMessage[]; hasMore: boolean }>;
  drafts: Record<string, AssistantDraft>;
  draftFiles: Map<string, AssistantDraftFiles>;
  /** As pendências citadas pelas mensagens carregadas, por id. */
  pendings: Record<string, Record<string, AssistantPending>>;
}>(() => ({ place: null, chats: {}, drafts: storedDrafts(), draftFiles: new Map(), pendings: {} }));
let draftsStored = true;
useAssistantSnapshot.subscribe((s, before) => {
  if (s.drafts === before.drafts) return;
  try {
    prefs.set(DRAFTS_KEY, JSON.stringify(Object.fromEntries(Object.entries(s.drafts).filter(([, draft]) => draft.text).map(([id, { text, mentions }]) => [id, { text, mentions }]))));
    draftsStored = true;
  } catch { draftsStored = false; }
});

/** Esquece a conversa e o rascunho das máquinas removidas. As cópias dos anexos saem antes, por
 * `releaseAssistantDraftFiles`. */
export function forgetAssistantServers(ids: readonly string[]): void {
  useAssistantSnapshot.setState((s) => {
    const drop = <T,>(record: Record<string, T>) => Object.fromEntries(Object.entries(record).filter(([id]) => !ids.includes(id)));
    const draftFiles = new Map([...s.draftFiles].filter(([id]) => !ids.includes(id)));
    return { chats: drop(s.chats), drafts: drop(s.drafts), draftFiles, pendings: drop(s.pendings) };
  });
}

const NO_PENDINGS: Readonly<Record<string, AssistantPending>> = {};
export const useAssistantPendings = (serverId: string) => useAssistantSnapshot((s) => s.pendings[serverId] ?? NO_PENDINGS);
/** Junta as pendências lidas às guardadas; a que não mudou fica com o mesmo objeto, para a linha não redesenhar, e a leitura
 * mais velha que a guardada não desfaz uma ação recente (`updated_at` é RFC 3339 em UTC: a ordem das strings é a do tempo). */
export function mergeAssistantPendings(serverId: string, list: readonly AssistantPending[] | undefined): void {
  if (!list?.length) return;
  useAssistantSnapshot.setState((s) => {
    const current = s.pendings[serverId] ?? NO_PENDINGS;
    let next: Record<string, AssistantPending> | null = null;
    for (const p of list) {
      const old = current[p.id];
      if (old && (old.updated_at > p.updated_at || (old.updated_at === p.updated_at && old.state === p.state))) continue;
      (next ??= { ...current })[p.id] = p;
    }
    return next ? { pendings: { ...s.pendings, [serverId]: next } } : s;
  });
}

export const useAssistantDraft = (serverId: string) => useAssistantSnapshot((s) => s.drafts[serverId] ?? EMPTY_DRAFT);
export const assistantDraft = (serverId: string) => useAssistantSnapshot.getState().drafts[serverId] ?? EMPTY_DRAFT;
/** Falso = o texto só existe na memória. */
export function patchAssistantDraft(serverId: string, patch: Partial<AssistantDraft>): boolean {
  useAssistantSnapshot.setState((s) => ({ drafts: { ...s.drafts, [serverId]: { ...(s.drafts[serverId] ?? EMPTY_DRAFT), ...patch } } }));
  return draftsStored;
}
/** A frase no singular ou no plural, pela contagem. */
export const counted = (count: number, one: () => string, many: (p: { count: number }) => string) => (count === 1 ? one() : many({ count }));
export const hhmm = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
/** A pausa na digitação que grava um texto sozinho. */
export const DEBOUNCE_MS = 700;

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

/** Valor em dólar no formato do idioma: "0,50" em português. */
export const formatBudget = (usd: number) => {
  const text = usd.toFixed(2);
  return getLocale() === 'en' ? text : text.replace('.', ',');
};
