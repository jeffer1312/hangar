import { apiFetchForServer, type CreateSessionBody } from './api';
import type { Server } from './servers';
import { validateWebhook, type TaskWebhook, type WebhookCapability, type WebhookCredentials, type WebhookDelivery, type WebhookTrigger } from './webhookTrigger';

export type TaskSchedule = { kind: 'once'; at: string } | { kind: 'weekly'; time: string; weekdays: number[] } | { kind: 'interval'; minutes: number }
  | ({ kind: 'webhook' } & WebhookTrigger);
/** O que a tarefa guarda da abertura: a mesma lista de `SCHEDULED_LAUNCH` (crates/hangar-session-open-fields), conferida lá. */
export const SCHEDULED_LAUNCH_FIELDS = ['cwd', 'provider', 'config_dir', 'codex_account', 'engine', 'engine_account', 'model', 'effort', 'service_tier',
  'permission_mode', 'subagent_model', 'claude_customizations', 'jev', 'code_mode', 'omp_profile', 'read_only', 'headless'] as const;
export type TaskLaunch = Pick<CreateSessionBody, Exclude<(typeof SCHEDULED_LAUNCH_FIELDS)[number], 'code_mode' | 'read_only'>> & { code_mode?: boolean; read_only?: boolean };
export type TaskVisibility = 'visible' | 'hidden' | 'hidden_notify';
export type TaskTarget = { kind: 'new'; launch: TaskLaunch; worktree: boolean; base?: string; session_name?: string } | { kind: 'session'; name: string; session_key?: string; conversation?: string };
/** De onde vêm a etapa e o título do cartão da conversa; sem controle na tela, e a edição que não o manda o conserva. */
export interface TaskCardFields { step?: string; title?: string }
export interface ScheduledTaskInput { name: string; prompt: string; enabled: boolean; schedule: TaskSchedule; target: TaskTarget; visibility?: TaskVisibility; card?: TaskCardFields }
export interface ScheduledTask extends ScheduledTaskInput {
  id: string; revision: number; next_run_at: string | null; last_run_at: string | null;
  last_status: 'never' | 'dispatching' | 'sent' | 'failed' | 'uncertain' | 'skipped';
  last_error: string | null; last_session: string | null; webhook?: TaskWebhook;
}
/** A resposta de criar ou editar; `credentials` vem uma vez só, quando o endereço ou o segredo nasceu neste pedido. */
export type SavedScheduledTask = ScheduledTask & { credentials?: WebhookCredentials };
/** Tarefa gravada por outra versão, que este servidor não consegue ler: só dá para apagar. */
export interface UnreadableTask { id: string; reason: string; name?: string }
/** `automatic: false`: a máquina só executa pelo botão. Servidor antigo não manda `automatic` nem `unreadable`. */
export interface ScheduledTasksList { tasks: ScheduledTask[]; unreadable?: UnreadableTask[]; server_time: string; timezone: string; automatic?: boolean; webhook?: WebhookCapability }
const root = '/api/scheduled-tasks';
const taskPath = (id: string) => `${root}/${encodeURIComponent(id)}`;
/** O endereço nasce no Connect antes da resposta, e as credenciais só vêm nela: desistir cedo as perde. */
const SLOW = 60_000;
// Sem `webhooks=1`, o servidor esconde a tarefa com webhook: o app antigo quebra com ela.
export const getScheduledTasks = (server: Server) => apiFetchForServer<ScheduledTasksList>(server, `${root}?webhooks=1`);
export const rotateTaskWebhook = (server: Server, id: string) => apiFetchForServer<{ credentials: WebhookCredentials }>(server, `${taskPath(id)}/webhook/rotate`, { method: 'POST' }, SLOW);
export const getTaskDeliveries = (server: Server, id: string) => apiFetchForServer<{ deliveries: WebhookDelivery[] }>(server, `${taskPath(id)}/webhook/deliveries`);
/** `request_id` repetido devolve a tarefa já criada: a nova tentativa após resposta perdida não duplica. */
export const createScheduledTask = (server: Server, input: ScheduledTaskInput & { request_id?: string }) => apiFetchForServer<SavedScheduledTask>(server, root, { method: 'POST', body: JSON.stringify(input) }, SLOW);
// Sem `target`, vale o destino gravado agora: a execução pode tê-lo seguido sem subir a revisão.
export const updateScheduledTask = (server: Server, id: string, revision: number, input: Omit<ScheduledTaskInput, 'target'> & Partial<Pick<ScheduledTaskInput, 'target'>>) => apiFetchForServer<SavedScheduledTask>(server, taskPath(id), { method: 'PUT', body: JSON.stringify({ ...input, revision }) }, SLOW);
export const setScheduledTaskEnabled = (server: Server, id: string, revision: number, enabled: boolean) => apiFetchForServer<ScheduledTask>(server, `${taskPath(id)}/enabled`, { method: 'PATCH', body: JSON.stringify({ enabled, revision }) });
export const runScheduledTask = (server: Server, id: string) => apiFetchForServer<{ ok: true }>(server, `${taskPath(id)}/run`, { method: 'POST' });
export const deleteScheduledTask = (server: Server, id: string, revision: number) => apiFetchForServer<void>(server, `${taskPath(id)}?revision=${revision}`, { method: 'DELETE' });
/** Sem revisão: ela está no corpo que o servidor não lê. O servidor recusa este pedido para tarefa legível. */
export const deleteUnreadableTask = (server: Server, id: string) => apiFetchForServer<void>(server, taskPath(id), { method: 'DELETE' });
export const unreadableTaskDetail = (row: UnreadableTask) => [row.name, row.id, row.reason].filter(Boolean).join(' · ');

// Cada leitura traz a lista inteira: sem reaproveitar o que não mudou, toda linha ganha objeto novo e o memo não segura nada.
export function reuseUnchangedTasks(prev: readonly ScheduledTask[] | undefined, next: ScheduledTask[]): ScheduledTask[] {
  const old = new Map(prev?.map((task) => [task.id, task]));
  return next.map((task) => {
    const kept = old.get(task.id);
    return kept && JSON.stringify(kept) === JSON.stringify(task) ? kept : task;
  });
}

export type TaskValidation = 'name' | 'prompt' | 'days' | 'time' | 'interval' | 'date' | 'folder' | 'session' | 'conditions' | 'signature' | 'coalesce';
const validTime = (time: string) => /^([01]\d|2[0-3]):[0-5]\d$/.test(time);
function validInstant(at: string): boolean {
  const match = /^(\d{4})-(\d{2})-(\d{2})T([01]\d|2[0-3]):([0-5]\d):([0-5]\d)(?:\.\d+)?(?:Z|[+-](?:[01]\d|2[0-3]):[0-5]\d)$/.exec(at);
  if (!match || !Number.isFinite(Date.parse(at))) return false;
  const day = new Date(Date.UTC(+match[1], +match[2] - 1, +match[3]));
  return day.getUTCMonth() === +match[2] - 1 && day.getUTCDate() === +match[3];
}
export function validateScheduledTask(task: ScheduledTaskInput, now = Date.now(), original?: ScheduledTaskInput): TaskValidation | null {
  if (!task.name.trim()) return 'name';
  if (!task.prompt.trim()) return 'prompt';
  const s = task.schedule;
  if (s.kind === 'weekly') {
    if (!s.weekdays.length || s.weekdays.some((d) => !Number.isInteger(d) || d < 0 || d > 6)) return 'days';
    if (!validTime(s.time)) return 'time';
  } else if (s.kind === 'interval') {
    if (!Number.isSafeInteger(s.minutes) || s.minutes < 1) return 'interval';
  } else if (s.kind === 'webhook') {
    const invalid = validateWebhook(s);
    if (invalid) return invalid;
  } else {
    const unchanged = original?.schedule.kind === 'once' && original.schedule.at === s.at;
    if (!validInstant(s.at) || (!unchanged && Date.parse(s.at) <= now)) return 'date';
  }
  if (task.target.kind === 'new' && !task.target.launch.cwd?.trim()) return 'folder';
  if (task.target.kind === 'session' && !task.target.name.trim()) return 'session';
  return null;
}

/** A data pertence à máquina escolhida, mesmo quando o celular está em outro fuso. */
export function taskDateParts(instant: string, timezone: string): { date: string; time: string } {
  const parts = new Intl.DateTimeFormat('en-GB', { timeZone: timezone, year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).formatToParts(new Date(instant));
  const part = (kind: Intl.DateTimeFormatPartTypes) => parts.find((p) => p.type === kind)!.value;
  return { date: `${part('day')}/${part('month')}/${part('year')}`, time: `${part('hour')}:${part('minute')}` };
}

/** Hora curta da marca na linha: `HH:mm` no mesmo dia de `now`, senão `dd/MM HH:mm`; sem horário válido, `null`. */
export function scheduledBadgeTime(nextRunAt: string | null | undefined, now = Date.now(), timezone?: string): string | null {
  const at = nextRunAt ? Date.parse(nextRunAt) : NaN;
  if (!Number.isFinite(at)) return null;
  const tz = timezone ?? Intl.DateTimeFormat().resolvedOptions().timeZone;
  const next = taskDateParts(new Date(at).toISOString(), tz);
  return next.date === taskDateParts(new Date(now).toISOString(), tz).date ? next.time : `${next.date.slice(0, 5)} ${next.time}`;
}

export function taskDateToInstant(date: string, time: string, timezone: string): string | null {
  const match = /^(\d{2})\/(\d{2})\/(\d{4})$/.exec(date);
  if (!match || !validTime(time)) return null;
  const [, day, month, year] = match;
  const wall = Date.UTC(+year, +month - 1, +day, +time.slice(0, 2), +time.slice(3));
  if (!validInstant(`${year}-${month}-${day}T${time}:00Z`)) return null;
  try {
    const offsets = new Set<number>();
    // Os dois lados da transição precisam participar, inclusive quando a mudança não é de uma hora.
    for (let hours = -48; hours <= 48; hours += 6) {
      const sample = wall + hours * 3600000;
      const shown = taskDateParts(new Date(sample).toISOString(), timezone);
      const [d, mo, y] = shown.date.split('/').map(Number);
      const observed = Date.UTC(y, mo - 1, d, +shown.time.slice(0, 2), +shown.time.slice(3));
      offsets.add(observed - sample);
    }
    const candidates = [...offsets].map((offset) => new Date(wall - offset).toISOString()).filter((instant) => {
      const shown = taskDateParts(instant, timezone);
      return shown.date === date && shown.time === time;
    });
    return candidates.length === 1 ? candidates[0] : null;
  } catch { return null; }
}
