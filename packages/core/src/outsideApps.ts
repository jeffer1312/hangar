// Apps de fora ligados ao Hangar pelo MCP: o que o servidor diz deles e em que ponto a ligação está.
// O nativo lê a mesma lista de apps (`outsideApps.json`) e repete as regras em `desktop-native/src/api/outside_apps.rs`.
import { apiFetchForServer } from './api';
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
  id: string; kind: string; name: string; address: string; connected_at: number; last_seen: number | null;
  unread: number; notes: OutsideNote[]; opened: OutsideSession[];
}
export interface OutsideAppsView {
  rev: number;
  /** O endereço do MCP; `null` com o Hangar Connect desligado. */
  address: string | null;
  connect_ready: boolean;
  /** O arquivo dos apps não se leu: nada se conecta até ele voltar. */
  fault: boolean;
  window: { kind: string; stage: OutsideWindowStage; expires_at: number; app_id?: string } | null;
  requests: OutsideRequest[];
  apps: ConnectedApp[];
}

const ROOT = '/api/outside-apps';
/** O servidor segura a leitura com `since` por até 8 s. */
const WATCH_MS = 20_000;
const send = (s: Server, method: string, path: string, body?: unknown) => apiFetchForServer<{ ok: true }>(s, `${ROOT}${path}`, {
  method, ...(body === undefined ? {} : { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
});
const id = encodeURIComponent;

export function readOutsideApps(s: Server, since?: number, signal?: AbortSignal): Promise<OutsideAppsView> {
  return apiFetchForServer(s, since === undefined ? ROOT : `${ROOT}?since=${since}`, signal ? { signal } : undefined, WATCH_MS);
}
/** Da mais nova à mais velha; `before` é o `id` da última já mostrada. */
export const readOutsideHistory = (s: Server, app: string, before?: number, signal?: AbortSignal): Promise<OutsideHistory> =>
  apiFetchForServer(s, `${ROOT}/${id(app)}/history${before === undefined ? '' : `?before=${before}`}`, signal ? { signal } : undefined);
export const openOutsideWindow = (s: Server, app: OutsideAppKind) => send(s, 'POST', '/window', { app });
export const closeOutsideWindow = (s: Server) => send(s, 'DELETE', '/window');
export const answerOutsideRequest = (s: Server, request: string, decision: 'allow' | 'decline') => send(s, 'POST', `/requests/${id(request)}`, { decision });
export const disconnectOutsideApp = (s: Server, app: string) => send(s, 'DELETE', `/${id(app)}`);
export const leaveOutsideNote = (s: Server, app: string, text: string) => send(s, 'POST', `/${id(app)}/notes`, { text });
export const removeOutsideNote = (s: Server, app: string, note: string) => send(s, 'DELETE', `/${id(app)}/notes/${id(note)}`);

/** O que vai para a área de transferência. */
export function outsideAppCopy(app: OutsideAppEntry, address: string): string {
  if (app.handoff !== 'message') return address;
  return app.kind === 'grok' ? m.outside_apps_message_grok({ url: address }) : m.outside_apps_message_muse({ url: address });
}
export const outsideAppLink = (app: OutsideAppEntry, address: string): string => app.link.replace('{url}', encodeURIComponent(address));

/** Onde a ligação está: `steps` até chegar um pedido, `expired` quando o prazo passou sem nenhum. */
export type OutsidePhase = 'steps' | 'allow' | 'linking' | 'done' | 'declined' | 'expired';
export function outsidePhase(view: OutsideAppsView, kind: OutsideAppKind): OutsidePhase {
  if (view.window?.kind !== kind) return 'expired';
  if (view.window.stage === 'linked') return 'done';
  if (view.window.stage === 'linking') return 'linking';
  if (view.requests.length) return 'allow';
  return view.window.stage === 'declined' ? 'declined' : 'steps';
}

/** O app ligado deste tipo. `other` pode ter vários: cada um é uma linha própria. */
export const connectedOf = (view: OutsideAppsView, kind: OutsideAppKind): ConnectedApp[] => view.apps.filter((app) => app.kind === kind);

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
    default: return m.outside_apps_session_closed({ app });
  }
}
