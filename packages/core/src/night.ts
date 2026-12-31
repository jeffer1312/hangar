// Modo noite (`/api/night`, só do dono): o retrato de cada máquina, ligar, desligar, o relatório da volta e as contas do
// mostrador. Horas do servidor em segundos desde a época.
import { apiFetchForServer } from './api';
import { formatCountdown } from './format';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export interface NightSession { name: string; included: boolean; can_merge: boolean; deadline: number | null; recommended: boolean }
export interface NightView {
  on: boolean; id: string | null; started_at: number | null; ends_at: number | null;
  /** O relógio da máquina: o que falta se conta por ele, não pelo do aparelho. */
  now: number;
  sessions: NightSession[];
  /** O relatório mais novo que ninguém abriu ainda. */
  unseen: string | null;
  closing: boolean;
  /** Junto de `closing`: a última tentativa de montar o relatório falhou. */
  closing_failed: boolean;
  /** Todas podem mesclar, também as que abrirem depois; `can_merge` de cada uma segue sendo a escolha dela. Ausente em servidor antigo. */
  merge_all?: boolean | null;
}
/** `known`: os nomes que o app viu; a sessão que mudou de nome depois disso fica como estava. `merge_all` nulo: a chave da
 *  máquina fica como está. */
export interface NightStart { id: string; ends_at: number; excluded: string[]; can_merge: string[]; merge_all: boolean | null; notify: boolean; known: string[] }
export type NightKind = 'merge' | 'eas' | 'delete' | 'force_push' | 'restart' | 'window' | 'message' | 'vault' | 'mode' | 'question' | 'permission' | 'secret';
export interface NightPr { number: number; state: 'open' | 'merged' | 'closed'; pipeline: string | null; url: string }
export interface NightWaiting { id: string; key: string; session: string; kind: NightKind; detail: string;
  /** O arquivo ou a branch da ação, quando é um só. Ausente em relatório ou servidor antigo. */
  target?: string | null; pr: NightPr | null; at: number; resolved: boolean;
  /** A sessão não está mais na lista da máquina. Ausente quando o servidor não soube dizer. */
  closed?: boolean | null;
  /** O id da conversa. Ausente em relatório ou servidor antigo. */
  conversation?: string | null }
export interface NightChoice { id: string; key: string; session: string; at: number; question: string; answer: string | null; options: string[]; changed_to: string | null }
/** `key` segue a sessão no rename. `pr_unchecked`: a consulta do PR falhou, e `pr` vazio não quer dizer que não há. */
export interface NightFinished { key: string; session: string; summary: string; pr: NightPr | null; pr_unchecked: boolean; closed?: boolean | null; conversation?: string | null }
export interface NightReport {
  id: string; started_at: number; ended_at: number; seen: boolean;
  waiting: NightWaiting[]; choices: NightChoice[]; finished: NightFinished[]; working: string[];
}
export type NightAction =
  | { action: 'seen'; id: string }
  | { action: 'authorize'; id: string; item: string }
  | { action: 'change'; id: string; item: string; answer: string };

/** A nota da escolha na conversa (`notice_meta.kind === 'night_choice'`). */
export interface NightChoiceMeta {
  kind: 'night_choice'; report_id: string; choice_id: string; at: number; question: string; answer: string | null; options: string[]; changed_to: string | null;
}

const post = <T>(s: Server, path: string, body: unknown, timeoutMs?: number) =>
  apiFetchForServer<T>(s, path, { method: 'POST', body: JSON.stringify(body) }, timeoutMs);

export const getNight = (s: Server) => apiFetchForServer<NightView>(s, '/api/night');
/** Ligar instala a trava dos agentes antes de responder. */
export const startNight = (s: Server, start: NightStart) => post<NightView>(s, '/api/night', start, 30_000);
export const stopNight = (s: Server) => post<NightView>(s, '/api/night/stop', {});
export const getNightReports = (s: Server) => apiFetchForServer<NightReport[]>(s, '/api/night/reports');
export const actOnNight = (s: Server, action: NightAction) => post<unknown>(s, '/api/night/reports', action, 30_000);

export const NIGHT_STEP_MIN = 5;
export const NIGHT_MAX_MIN = 12 * 60;
export const DAY_MIN = 24 * 60;

/** O mesmo id em todas as máquinas da noite; vira nome de arquivo no servidor. */
export const newNightId = (now = Date.now(), random = Math.random()) =>
  `n-${now.toString(36)}-${Math.floor(random * 0xffffffff).toString(36).padStart(7, '0')}`;

export const minuteOfDay = (date: Date) => date.getHours() * 60 + date.getMinutes();

/** A próxima vez que o relógio marca `minute`, nunca além de 12 h nem a menos de um passo daqui. */
export function nightEnd(now: Date, minute: number): Date {
  const span = (minute - minuteOfDay(now) + DAY_MIN) % DAY_MIN;
  if (span < NIGHT_STEP_MIN || span > NIGHT_MAX_MIN) {
    // Do lado do começo o arraste para no mínimo; do outro, no máximo.
    const nearStart = span < NIGHT_STEP_MIN || span > (DAY_MIN + NIGHT_MAX_MIN) / 2;
    const at = new Date(now.getTime() + (nearStart ? NIGHT_STEP_MIN * 2 : NIGHT_MAX_MIN - NIGHT_STEP_MIN) * 60_000);
    at.setMinutes(Math.floor(at.getMinutes() / NIGHT_STEP_MIN) * NIGHT_STEP_MIN, 0, 0);
    return at;
  }
  const at = new Date(now);
  at.setMinutes(at.getMinutes() + span, 0, 0);
  return at;
}

/** 6 da manhã, ou 7 h daqui quando 6 h já está perto demais ou longe demais. */
export function defaultNightEnd(now: Date): Date {
  const span = (6 * 60 - minuteOfDay(now) + DAY_MIN) % DAY_MIN;
  return nightEnd(now, span >= 60 && span <= NIGHT_MAX_MIN ? 6 * 60 : (Math.round(minuteOfDay(now) / NIGHT_STEP_MIN) * NIGHT_STEP_MIN + 7 * 60) % DAY_MIN);
}

export function nightDuration(seconds: number): string {
  const minutes = Math.max(0, Math.ceil(seconds / 60));
  const [h, min] = [Math.floor(minutes / 60), minutes % 60];
  if (!h) return m.night_duration_m({ m: min });
  return min ? m.night_duration_hm({ h, m: String(min).padStart(2, '0') }) : m.night_duration_h({ h });
}

/** "1:48" do que falta para a pergunta seguir sozinha. */
export const nightCountdown = (seconds: number) => formatCountdown(Math.max(0, Math.ceil(seconds)));

export type OnServer<T> = T & { serverId: string };
/** A noite inteira: os relatórios das máquinas com o mesmo id, juntos. */
export interface NightJoined {
  id: string; started_at: number; ended_at: number; seen: boolean; serverIds: string[];
  waiting: OnServer<NightWaiting>[]; choices: OnServer<NightChoice>[]; finished: OnServer<NightFinished>[]; working: OnServer<{ session: string }>[];
}

/** Da noite mais nova à mais antiga. Vista em uma máquina não basta: quem marca, marca em todas as que respondem. */
export function joinNights(byServer: { serverId: string; reports: NightReport[] }[]): NightJoined[] {
  const nights = new Map<string, NightJoined>();
  for (const { serverId, reports } of byServer) {
    for (const r of reports) {
      const on = <T,>(items: T[]) => items.map((item) => ({ ...item, serverId }));
      const night = nights.get(r.id) ?? { id: r.id, started_at: r.started_at, ended_at: r.ended_at, seen: true, serverIds: [],
        waiting: [], choices: [], finished: [], working: [] };
      night.started_at = Math.min(night.started_at, r.started_at);
      night.ended_at = Math.max(night.ended_at, r.ended_at);
      night.seen &&= r.seen;
      night.serverIds.push(serverId);
      night.waiting.push(...on(r.waiting));
      night.choices.push(...on(r.choices));
      night.finished.push(...on(r.finished));
      night.working.push(...on(r.working.map((session) => ({ session }))));
      nights.set(r.id, night);
    }
  }
  for (const night of nights.values()) {
    night.waiting.sort((a, b) => a.at - b.at);
    night.choices.sort((a, b) => a.at - b.at);
  }
  return [...nights.values()].sort((a, b) => b.started_at - a.started_at);
}

export const nightWaitingOpen = (night: NightJoined) => night.waiting.filter((w) => !w.resolved).length;

const AUTHORIZABLE: readonly NightKind[] = ['merge', 'eas', 'delete', 'force_push', 'restart', 'window', 'message', 'vault'];
/** Lista do que pode: tipo que este app não conhece não ganha um botão que o servidor recusaria. */
export const canAuthorize = (w: NightWaiting) => !w.resolved && AUTHORIZABLE.includes(w.kind);

export interface NightGroup { serverId: string; session: string; closed: boolean; items: OnServer<NightWaiting>[] }
/** Quem anotou só com o nome não tem chave. */
const nightKeyed = (item: NightWaiting) => !!item.key && !item.key.startsWith('n:');
/** Um grupo por sessão, na ordem do primeiro pedido; as fechadas, onde não há o que autorizar, vão para o fim. */
export function nightGroups(waiting: readonly OnServer<NightWaiting>[]): NightGroup[] {
  const groups: NightGroup[] = [];
  for (const item of waiting) {
    const { serverId, session } = item;
    const closed = item.closed === true;
    // O nome da que fechou pode ter sido usado de novo; a viva relançada troca de chave e segue sendo uma só.
    const group = groups.find((other) => other.serverId === serverId && other.closed === closed && other.session === session
      && (!closed || !nightKeyed(item) || other.items.every((mate) => !nightKeyed(mate) || mate.key === item.key)));
    if (group) group.items.push(item);
    else groups.push({ serverId, session, closed, items: [item] });
  }
  return groups.sort((a, b) => Number(a.closed) - Number(b.closed));
}

/** A conversa da sessão que fechou (`file` é o `conversation` do item). O relatório antigo não diz qual é: vale o nome, se só uma o tem. */
export function nightConversation<T extends { session_id: string; name?: string | null }>(entries: readonly T[], session: string, file?: string | null): T | undefined {
  const found = entries.filter((entry) => (file ? file.includes(entry.session_id) : entry.name === session));
  return found.length === 1 ? found[0] : undefined;
}

export function nightKindLabel(w: Pick<NightWaiting, 'kind' | 'detail' | 'target' | 'pr'>): string {
  if (w.kind === 'merge') return w.pr ? m.night_kind_merge_pr({ number: w.pr.number }) : w.target ? m.night_kind_push({ branch: w.target }) : m.night_kind_merge();
  if (w.kind === 'delete' && w.target) return m.night_kind_delete_one({ name: w.target });
  if (w.kind === 'window' && w.detail === 'browser_open') return m.night_kind_browser();
  if (w.kind === 'vault' && w.detail === 'connect_assistant') return m.night_kind_assistant();
  const label = { eas: m.night_kind_eas, delete: m.night_kind_delete, force_push: m.night_kind_force_push, restart: m.night_kind_restart,
    'window': m.night_kind_window, message: m.night_kind_message, vault: m.night_kind_vault, mode: m.night_kind_mode,
    question: m.night_kind_question, permission: m.night_kind_permission, secret: m.night_kind_secret }[w.kind];
  // Tipo que este app não conhece: vale o detalhe que o servidor mandou.
  return label ? label() : m.night_kind_question();
}

export function nightPrLabel(pr: NightPr): string {
  const number = { number: pr.number };
  if (pr.state === 'merged') return m.night_pr_merged(number);
  if (pr.state === 'closed') return m.night_pr_closed(number);
  if (pr.pipeline === 'failed') return m.night_pr_failed(number);
  return pr.pipeline === 'running' || pr.pipeline === 'pending' ? m.night_pr_running(number) : m.night_pr_ready(number);
}
