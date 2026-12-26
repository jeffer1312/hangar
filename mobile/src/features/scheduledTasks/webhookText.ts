import { CI_FIELDS, githubEvents, isCiFailed, promptWithFieldNames, type WebhookDelivery, type WebhookOp, type WebhookTrigger } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const FIELDS: Record<string, () => string> = {
  [CI_FIELDS.event]: m.scheduled_webhook_field_event, [CI_FIELDS.result]: m.scheduled_webhook_field_result, [CI_FIELDS.branch]: m.scheduled_webhook_field_branch,
  [CI_FIELDS.origin]: m.scheduled_webhook_field_origin, [CI_FIELDS.link]: m.scheduled_webhook_field_link, [CI_FIELDS.commit]: m.scheduled_webhook_field_commit,
  [CI_FIELDS.workflow]: m.scheduled_webhook_field_workflow, [CI_FIELDS.whole]: m.scheduled_webhook_field_whole,
};
const OPS: Record<WebhookOp, () => string> = { eq: m.scheduled_webhook_op_eq, ne: m.scheduled_webhook_op_ne, in: m.scheduled_webhook_op_in,
  starts_with: m.scheduled_webhook_op_starts_with, exists: m.scheduled_webhook_op_exists };
const CONDITION_FIELDS: readonly string[] = [CI_FIELDS.event, CI_FIELDS.result, CI_FIELDS.branch, CI_FIELDS.origin];
/** O nome da condição pronta; `null`: a pessoa escreve o caminho, e `body` no meio da digitação não vira nome. */
export const knownField = (path: string) => (CONDITION_FIELDS.includes(path) ? FIELDS[path]() : null);
export const fieldName = (path: string) => FIELDS[path]?.() ?? path;
export const opName = (op: WebhookOp) => OPS[op]?.() ?? op;
export const conditionsText = (count: number) => (count === 0 ? m.scheduled_webhook_condition_none() : count === 1 ? m.scheduled_webhook_condition_one() : m.scheduled_webhook_conditions({ count }));
export const promptText = (prompt: string) => promptWithFieldNames(prompt, fieldName);
export const defaultPrompt = () => m.scheduled_webhook_default_prompt({ link: `{{${CI_FIELDS.link}}}`, commit: `{{${CI_FIELDS.commit}}}` });

export function webhookScheduleText(trigger: WebhookTrigger): string {
  if (trigger.source !== 'github') return m.scheduled_webhook();
  return isCiFailed(trigger) ? `${m.scheduled_webhook_schedule_github()} · ${m.scheduled_webhook_ci()}` : m.scheduled_webhook_schedule_github();
}
export function eventsText(trigger: WebhookTrigger): string {
  const events = githubEvents(trigger);
  return events ? events.map((event) => (event === 'workflow_run' ? m.scheduled_webhook_event_workflow_run() : event)).join(', ') : m.scheduled_webhook_event_all();
}

/** Por que a máquina não recebe avisos; motivo que este app não conhece aparece cru. */
export function capabilityText(reason: string | null): string {
  switch (reason) {
    case 'connect_unlinked': case 'connect_off': case 'machine_refused': return m.scheduled_webhook_off_connect();
    case 'machine_pending': return m.scheduled_webhook_off_pending();
    case 'service_old': return m.scheduled_webhook_off_old();
    case 'automation_off': return m.scheduled_automatic_off();
    case 'keyring_locked': return m.scheduled_webhook_off_locked();
    case 'keyring_lost': return m.scheduled_webhook_off_lost();
    case 'keyring_unsupported': return m.scheduled_webhook_off_unsupported();
    default: return m.scheduled_webhook_off_service({ reason: reason ?? '' });
  }
}
export function problemText(problem: string): string {
  if (problem === 'hook_quota') return m.scheduled_webhook_problem_quota();
  return problem === 'secret_unreadable' ? m.scheduled_webhook_problem_secret() : m.scheduled_webhook_problem_address();
}

const OUTCOMES: Record<string, () => string> = { waiting: m.scheduled_webhook_outcome_waiting, dispatching: m.scheduled_status_dispatching, sent: m.scheduled_status_sent,
  failed: m.scheduled_status_failed, uncertain: m.scheduled_status_uncertain, ignored: m.scheduled_webhook_outcome_ignored, lost: m.scheduled_webhook_outcome_lost };
const REASONS: Record<string, () => string> = { signature: m.scheduled_webhook_reason_signature, duplicate: m.scheduled_webhook_reason_duplicate,
  disabled: m.scheduled_webhook_reason_disabled, queue_full: m.scheduled_webhook_reason_queue_full, unreadable: m.scheduled_webhook_reason_unreadable,
  coalesced: m.scheduled_webhook_reason_coalesced, expired: m.scheduled_webhook_reason_expired, inbox_full: m.scheduled_webhook_reason_inbox_full,
  rate_limited: m.scheduled_webhook_reason_rate_limited, too_large: m.scheduled_webhook_reason_too_large };
/** O servidor manda "caminho op valor"; o que este app não reconhece aparece cru. */
export function conditionText(detail: string): string {
  const [path, op, ...value] = detail.split(' ');
  return op in OPS ? [fieldName(path), opName(op as WebhookOp), ...value].join(' ') : detail;
}
export function deliveryText(row: WebhookDelivery): string {
  const outcome = OUTCOMES[row.outcome]?.() ?? row.outcome;
  const reason = row.reason === 'filter' ? m.scheduled_webhook_reason_filter({ condition: conditionText(row.detail ?? '') }) : row.reason && (REASONS[row.reason]?.() ?? row.reason);
  const why = reason || (row.outcome === 'failed' || row.outcome === 'uncertain' ? row.detail : null);
  return `${row.count > 1 ? `${row.count} × ` : ''}${outcome}${why ? `: ${why}` : ''}`;
}
