// Apps de fora ligados ao Hangar pelo MCP: o que o servidor diz deles e em que ponto a ligação está.
// O nativo lê a mesma lista de apps (`outsideApps.json`) e repete as regras em `desktop-native/src/api/outside_apps.rs`.
import { apiFetchForServer, comTeto } from './api';
import catalog from './outsideApps.json';
import * as m from './paraglide/messages';
import type { Server } from './servers';

export type OutsideAppKind = 'muse' | 'chatgpt' | 'claude' | 'grok' | 'other';
/** `message`: a pessoa cola um pedido na conversa dele. `address`: cola o endereço nos ajustes. `open`: a página abre preenchida. */
export type OutsideAppHandoff = 'message' | 'address' | 'open';
export interface OutsideAppEntry { kind: OutsideAppKind; name: string; handoff: OutsideAppHandoff; link: string }

export const OUTSIDE_APPS = catalog as OutsideAppEntry[];
export const outsideApp = (kind: string): OutsideAppEntry => OUTSIDE_APPS.find((app) => app.kind === kind) ?? OUTSIDE_APPS[OUTSIDE_APPS.length - 1];
export const outsideAppName = (app: OutsideAppEntry): string => app.name || m.outside_apps_other();

export type OutsideWindowStage = 'waiting' | 'found' | 'linking' | 'linked' | 'declined';
export type OutsideSessionState = 'working' | 'asking' | 'done' | 'closed' | 'elsewhere' | 'unknown';
export interface OutsideNote { id: string; text: string; from?: string; at: number; read_at?: number }
export interface OutsideSession { session: string; at: number; state: OutsideSessionState; delivered: boolean }
export type OutsideAction = 'listed' | 'opened' | 'sent' | 'answered' | 'stopped' | 'closed' | 'read_session' | 'searched' 
  | 'memory_read' | 'memory_saved' | 'memory_removed' | 'scheduled' | 'integration' | 'browser' | 'files' | 'whatsapp' | 'other' | 'paused';
/** `target`: a sessão, o título da nota, a integração; nunca o texto de uma mensagem. */
export interface OutsideDeed { id: number; at: number; action: OutsideAction; target?: string; ok: boolean }
export interface OutsideHistory { items: OutsideDeed[]; more: boolean }
export interface OutsideRequest { id: string; code: string; name: string; returns_to: string }
export interface ConnectedApp {
  id: string; kind: string; name: string; address: string; last_seen: number | null;
  /** Muda a cada ação nova: o histórico só se relê com ela. */
  last_deed: number | null;
  notes: OutsideNote[]; opened: OutsideSession[];
}
export interface OutsideAppsView {
  rev: number;
  /** O endereço do MCP; `null` com o Hangar Connect desligado. */
  address: string | null;
  /** O arquivo dos apps não se leu: nada se conecta até ele voltar. */
  fault: boolean;
  /** `id`: sorteado por quem a abriu. A de outro id é de outra tela, talvez noutro aparelho. */
  'window': { id: string; kind: string; stage: OutsideWindowStage; expires_at: number; app_id?: string } | null;
  requests: OutsideRequest[];
  apps: ConnectedApp[];
}

const ROOT = '/api/outside-apps';
/** O servidor segura a leitura com `since` por até 8 s. */
const WATCH_MS = 20_000;
const ANSWER_MS = 8_000;
const send = (s: Server, method: string, path: string, body?: unknown) => apiFetchForServer<{ ok: true }>(s, `${ROOT}${path}`, {
  method, ...(body === undefined ? {} : { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
});
const id = encodeURIComponent;

export function readOutsideApps(s: Server, since?: number, signal?: AbortSignal): Promise<OutsideAppsView> {
  return apiFetchForServer(s, since === undefined ? ROOT : `${ROOT}?since=${since}`, { signal: comTeto(signal, WATCH_MS) });
}
/** Da mais nova à mais velha; `before` é o `id` da última já mostrada. */
export const readOutsideHistory = (s: Server, app: string, before?: number, signal?: AbortSignal): Promise<OutsideHistory> =>
  apiFetchForServer(s, `${ROOT}/${id(app)}/history${before === undefined ? '' : `?before=${before}`}`, { signal: comTeto(signal, ANSWER_MS) });

export function newOutsideWindow(): string {
  return globalThis.crypto?.randomUUID?.() ?? 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, (slot) => {
    const digit = Math.floor(Math.random() * 16);
    return (slot === 'x' ? digit : (digit & 3) | 8).toString(16);
  });
}
/** `mine`: o id de `newOutsideWindow`. Fechado, ele não abre mais: o pedido de abrir que chega atrasado é recusado. */
export const openOutsideWindow = (s: Server, app: OutsideAppKind, mine: string) => send(s, 'POST', '/window', { app, id: mine });
/** Só fecha a deste id. Não espera a máquina sair do descanso: a falha que ele conserta pode ter sido a que a pôs lá. */
export const closeOutsideWindow = (s: Server, mine: string): Promise<{ ok: true }> =>
  apiFetchForServer(s, `${ROOT}/window/${id(mine)}`, { method: 'DELETE' }, ANSWER_MS, true);
export const answerOutsideRequest = (s: Server, request: string, decision: 'allow' | 'decline') => send(s, 'POST', `/requests/${id(request)}`, { decision });
/** O que já tinha saído, por outra tela ou numa resposta que se perdeu, conta como desconectado. */
export const disconnectOutsideApp = (s: Server, app: string) => send(s, 'DELETE', `/${id(app)}`).catch((e: unknown): { ok: true } => {
  if ((e as { code?: unknown } | null)?.code === 'outside_app_unknown') return { ok: true };
  throw e;
});
export const leaveOutsideNote = (s: Server, app: string, text: string) => send(s, 'POST', `/${id(app)}/notes`, { text });
export const removeOutsideNote = (s: Server, app: string, note: string) => send(s, 'DELETE', `/${id(app)}/notes/${id(note)}`);

/** O que vai para a área de transferência. */
export function outsideAppCopy(app: OutsideAppEntry, address: string): string {
  if (app.handoff !== 'message') return address;
  return app.kind === 'grok' ? m.outside_apps_message_grok({ url: address }) : m.outside_apps_message_muse({ url: address });
}
export const outsideAppLink = (app: OutsideAppEntry, address: string): string => app.link.replace('{url}', encodeURIComponent(address));

/** Onde a ligação está: `steps` até chegar um pedido, `expired` quando a janela `mine` acabou ou outra tomou o lugar. */
export type OutsidePhase = 'steps' | 'allow' | 'linking' | 'done' | 'declined' | 'expired';
export function outsidePhase(view: OutsideAppsView, mine: string): OutsidePhase {
  const opened = view['window'];
  if (opened?.id !== mine) return 'expired';
  if (opened.stage === 'linked') return 'done';
  if (opened.stage === 'linking') return 'linking';
  if (view.requests.length) return 'allow';
  return opened.stage === 'declined' ? 'declined' : 'steps';
}

/** Como o app está, ao lado dele no palco. `phase` nula: ainda na escolha. `sent`: a pessoa já copiou ou abriu; `found`: o app já achou este Hangar. */
export function outsideStatusText(app: string, phase: OutsidePhase | null, sent: boolean, found: boolean): string {
  switch (phase) {
    case 'allow': return m.outside_apps_state_asking();
    case 'linking': return m.outside_apps_linking_title({ app });
    case 'done': return m.outside_apps_connected();
    case 'steps': return found ? m.outside_apps_step_found({ app }) : sent ? m.outside_apps_step_waiting({ app }) : m.outside_apps_state_missing();
    default: return m.outside_apps_state_missing();
  }
}

/** O app ligado deste tipo. `other` pode ter vários: cada um é uma linha própria. */
export const connectedOf = (view: OutsideAppsView, kind: OutsideAppKind): ConnectedApp[] => view.apps.filter((app) => app.kind === kind);

export const connectedName = (app: ConnectedApp): string => app.name || outsideAppName(outsideApp(app.kind));

export interface AppLine { key: string; entry: OutsideAppEntry; app: ConnectedApp | null; name: string }
/** Uma linha por app do catálogo. "Outro app" repete uma por conectado e continua oferecendo mais um. */
export function appLines(view: OutsideAppsView): AppLine[] {
  return OUTSIDE_APPS.flatMap((entry) => {
    const connected = connectedOf(view, entry.kind).map((app): AppLine => ({ key: app.id, entry, app, name: connectedName(app) }));
    return connected.length && entry.kind !== 'other' ? connected : [...connected, { key: entry.kind, entry, app: null, name: outsideAppName(entry) }];
  });
}

/** O app do cartão: o escolhido, enquanto existir; senão, o usado por último. */
export function shownApp(view: OutsideAppsView, picked: string | null): ConnectedApp | null {
  return view.apps.find((app) => app.id === picked)
    ?? view.apps.reduce<ConnectedApp | null>((best, app) => (best && (best.last_seen ?? 0) >= (app.last_seen ?? 0) ? best : app), null);
}

/** A leitura nova na frente do que já estava aberto. Sem mais nada depois dela, o resto já saiu do servidor. */
export function freshHistory(known: OutsideHistory | null, fresh: OutsideHistory): OutsideHistory {
  const end = fresh.items.at(-1);
  const older = fresh.more && known && end ? known.items.filter((deed) => deed.id < end.id) : [];
  return { items: [...fresh.items, ...older], more: older.length && known ? known.more : fresh.more };
}

/** Uma página mais antiga no fim do que já estava aberto. */
export function olderHistory(known: OutsideHistory, page: OutsideHistory): OutsideHistory {
  const end = known.items.at(-1);
  return { items: [...known.items, ...page.items.filter((deed) => !end || deed.id < end.id)], more: page.more };
}

/** Usado há menos de cinco minutos: para quem olha, é agora. */
export const usedNow = (app: ConnectedApp, nowSeconds: number): boolean => app.last_seen !== null && nowSeconds - app.last_seen < 300;

const DID: Record<OutsideAction, () => string> = {
  listed: m.outside_apps_did_listed,
  opened: m.outside_apps_did_opened,
  sent: m.outside_apps_did_sent,
  answered: m.outside_apps_did_answered,
  stopped: m.outside_apps_did_stopped,
  closed: m.outside_apps_did_closed,
  read_session: m.outside_apps_did_read_session,
  searched: m.outside_apps_did_searched,
  memory_read: m.outside_apps_did_memory_read,
  memory_saved: m.outside_apps_did_memory_saved,
  memory_removed: m.outside_apps_did_memory_removed,
  scheduled: m.outside_apps_did_scheduled,
  integration: m.outside_apps_did_integration,
  browser: m.outside_apps_did_browser,
  files: m.outside_apps_did_files,
  whatsapp: m.outside_apps_did_whatsapp,
  other: m.outside_apps_did_other,
  paused: m.outside_apps_did_paused,
};
/** O que o app fez e sobre o quê. Ação de um servidor mais novo leva a frase geral. */
export function outsideDeedText(deed: OutsideDeed): { title: string; detail: string } {
  const title = (Object.prototype.hasOwnProperty.call(DID, deed.action) ? DID[deed.action] : m.outside_apps_did_other)();
  if (deed.action === 'paused') return { title, detail: m.outside_apps_history_paused() };
  return { title, detail: [deed.target, deed.ok ? '' : m.outside_apps_history_not_done()].filter(Boolean).join(' · ') };
}

export function outsideSessionLine(app: string, session: OutsideSession | undefined): string {
  if (!session) return m.outside_apps_session_none();
  switch (session.state) {
    case 'working': return m.outside_apps_session_working({ app });
    case 'asking': return m.outside_apps_session_asking();
    case 'done': return session.delivered ? m.outside_apps_session_delivered({ app }) : m.outside_apps_session_done({ app });
    case 'elsewhere': return m.outside_apps_session_elsewhere({ app });
    case 'closed': return m.outside_apps_session_closed({ app });
    default: return m.outside_apps_session_unknown({ app });
  }
}

/** "Abrir sessão" só com a certeza de que ela existe. */
export const outsideSessionOpens = (session: OutsideSession): boolean => session.state !== 'closed' && session.state !== 'unknown';
