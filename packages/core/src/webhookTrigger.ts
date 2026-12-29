/** O gatilho por webhook da tarefa agendada (`crates/hangar-scheduled-tasks/src/webhook.rs`); o nativo repete em `desktop-native/src/app/scheduled/webhook.rs`. */
export type WebhookOp = 'eq' | 'ne' | 'in' | 'starts_with' | 'exists';
export const MAX_WEBHOOK_FILTERS = 16;
export const WEBHOOK_OPS: readonly WebhookOp[] = ['eq', 'ne', 'in', 'starts_with', 'exists'];
export interface WebhookFilter { path: string; op: WebhookOp; value?: string | string[] }
export interface WebhookSignature { header: string; prefix: string; encoding: 'hex' | 'base64' }
export interface WebhookTrigger {
  source: 'github' | 'other'; signature: WebhookSignature | null; filters: WebhookFilter[];
  coalesce: { key: string; minutes: number } | null; replay_key: string | null;
  /** Campo que mantém os avisos do mesmo assunto numa conversa; sem controle na tela, a edição o devolve como veio. */
  continue_by?: string | null;
}
/** O que a lista diz do endereço da tarefa; o token e o segredo nunca vêm. */
export interface TaskWebhook { problem: string | null; last_at: string | null }
/** Saem uma vez só. `url` nula: o endereço continua o mesmo, e só o segredo é novo. */
export interface WebhookCredentials { url: string | null; secret: string | null }
export interface WebhookDelivery {
  id: number; received_at: string; outcome: string; reason: string | null; detail: string | null;
  count: number; event: string | null; session: string | null;
}
/** Se esta máquina recebe avisos agora; servidor antigo não manda. */
export interface WebhookCapability { available: boolean; reason: string | null }

/** Os campos do aviso do GitHub Actions que as telas chamam pelo nome. */
export const CI_FIELDS = {
  event: 'headers.x-github-event', result: 'body.workflow_run.conclusion', branch: 'body.workflow_run.head_branch', origin: 'body.workflow_run.event',
  link: 'body.workflow_run.html_url', commit: 'body.workflow_run.head_sha', workflow: 'body.workflow_run.name', whole: 'body',
} as const;
export const GITHUB_SIGNATURE: WebhookSignature = { header: 'x-hub-signature-256', prefix: 'sha256=', encoding: 'hex' };

export const ciFailedTrigger = (): WebhookTrigger => ({
  source: 'github', signature: { ...GITHUB_SIGNATURE },
  filters: [
    { path: CI_FIELDS.event, op: 'eq', value: 'workflow_run' },
    { path: CI_FIELDS.result, op: 'in', value: ['failure', 'timed_out', 'startup_failure'] },
    { path: CI_FIELDS.branch, op: 'eq', value: 'main' },
    { path: CI_FIELDS.origin, op: 'eq', value: 'push' },
  ],
  coalesce: { key: CI_FIELDS.commit, minutes: 2 }, replay_key: 'headers.x-github-delivery',
});
export const otherTrigger = (): WebhookTrigger => ({ source: 'other', signature: { ...GITHUB_SIGNATURE }, filters: [], coalesce: null, replay_key: null });

const sameFilter = (a: WebhookFilter, b: WebhookFilter) => a.path === b.path && a.op === b.op && filterText(a) === filterText(b);
export function isCiFailed(trigger: WebhookTrigger): boolean {
  const preset = ciFailedTrigger().filters;
  return trigger.source === 'github' && trigger.filters.length === preset.length && preset.every((filter, i) => sameFilter(filter, trigger.filters[i]));
}

/** O valor como a pessoa o escreve: a lista de "é um de" separada por vírgula. */
export const filterText = (filter: WebhookFilter): string => (Array.isArray(filter.value) ? filter.value.join(', ') : filter.value ?? '');
export function filterFrom(path: string, op: WebhookOp, text: string): WebhookFilter {
  if (op === 'exists') return { path, op };
  return { path, op, value: op === 'in' ? text.split(',').map((item) => item.trim()).filter(Boolean) : text.trim() };
}

const validPath = (path: string) => /^(body|headers|query)(\.[^.{}\s][^.{}]*)+$/.test(path);
export function validateWebhook(trigger: WebhookTrigger): 'conditions' | 'signature' | 'coalesce' | null {
  if (trigger.filters.length > MAX_WEBHOOK_FILTERS || trigger.filters.some((f) => !validPath(f.path) || (f.op !== 'exists' && !filterText(f)))) return 'conditions';
  if (trigger.signature && !/^[A-Za-z0-9_-]{1,128}$/.test(trigger.signature.header)) return 'signature';
  const join = trigger.coalesce;
  if (join && (!validPath(join.key) || !Number.isInteger(join.minutes) || join.minutes < 1 || join.minutes > 60)) return 'coalesce';
  return null;
}

/** O pedido na lista, com o nome do campo no lugar de `{{campo}}`. */
export const promptWithFieldNames = (prompt: string, name: (path: string) => string): string =>
  prompt.replace(/\{\{([^{}]+)\}\}/g, (_, path: string) => name(path.trim()));

/** Os eventos a marcar no GitHub; sem condição de evento, todos (`null`). */
export function githubEvents(trigger: WebhookTrigger): string[] | null {
  const filter = trigger.filters.find((f) => f.path.toLowerCase() === CI_FIELDS.event && (f.op === 'eq' || f.op === 'in'));
  return filter ? [filter.value ?? []].flat() : null;
}
