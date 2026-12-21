import {
  assistantSettingsBody, errorText, putAssistantBeta, putAssistantSettings, type AssistantActivity, type AssistantDay, type AssistantDiscovery,
  type AssistantPlace, type AssistantSettings, type AssistantSettingsInput,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import { taskWeekdays } from '../scheduledTasks/TaskRow';
import { hhmm } from './model';

/** Segunda primeiro, como o mock: o índice é o do servidor (domingo = 0). */
export const WEEK_ORDER = [1, 2, 3, 4, 5, 6, 0];
export const weekdayName = (day: number) => taskWeekdays()[day];

/** "Casa (sem conexão)": a máquina e o motivo, nas listas de quem falhou. */
export const machineReason = (label: string, error: unknown) => `${label} (${errorText(error)})`;
/** As máquinas que não responderam à descoberta, cada uma com o motivo. */
export const unreachableMachines = (found: AssistantDiscovery) =>
  found.answers.flatMap((a) => ('error' in a ? [machineReason(a.server.label, a.error)] : [])).join(', ');

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString();
const dayAfter = (d: Date) => { const next = new Date(d); next.setDate(d.getDate() + 1); return next; };

/** "próxima rodada hoje às 14:00", pelo `next_run_at` que a máquina dona calculou. */
export function nextRunPhrase(at: string | null | undefined, now = new Date()): string {
  const next = at ? new Date(at) : null;
  if (!next || Number.isNaN(next.getTime())) return m.assistant_page_next_none();
  const time = hhmm(next);
  if (sameDay(next, now)) return m.assistant_page_next_today({ time });
  if (sameDay(next, dayAfter(now))) return m.assistant_page_next_tomorrow({ time });
  return m.assistant_page_next_day({ day: weekdayName(next.getDay()), time });
}

export function daysText(weekdays: readonly number[]): string {
  const days = new Set(weekdays);
  if (days.size === 7) return m.assistant_page_every_day();
  if (days.size === 5 && [1, 2, 3, 4, 5].every((d) => days.has(d))) return m.assistant_page_workdays();
  return days.size ? m.assistant_page_n_days({ count: days.size }) : m.assistant_page_no_days();
}

/** "Slack, GitHub e 6 sessões"; vazio sem nada lido. */
export function joinList(items: readonly string[]): string {
  if (items.length < 2) return items[0] ?? '';
  return m.assistant_page_and({ a: items.slice(0, -1).join(', '), b: items[items.length - 1] });
}
const sessionsText = (count: number) => (count === 1 ? m.assistant_page_sessions_one() : m.assistant_page_sessions({ count }));
export const readWhat = (apps: readonly string[], sessions: number) => joinList([...apps, ...(sessions > 0 ? [sessionsText(sessions)] : [])]);
export const cardsText = (count: number) => (count === 1 ? m.assistant_page_cards_one() : m.assistant_page_cards({ count }));

/** Uma linha da atividade recente: `lead` em negrito, `sep` antes do resto; `hi` marca quando ele agiu. */
export interface ActivityLine { lead: string; sep: string; rest: string; hi: boolean }
export function activityLine(a: AssistantActivity, appName: (id: string) => string): ActivityLine {
  const dot = ' · ';
  if (a.status === 'failed' || a.status === 'limited') return { lead: m.assistant_page_act_failed(), sep: '', rest: '', hi: false };
  const opened = a.actions.find((x) => x.tool === 'new_session');
  if (opened) {
    const args = (opened.arguments ?? {}) as Record<string, unknown>;
    const name = typeof args.nome === 'string' ? args.nome : '';
    const machine = typeof args.machine === 'string' ? args.machine : '';
    const where = machine ? m.assistant_page_act_session_on({ name, machine }) : name;
    return { lead: m.assistant_page_act_opened(), sep: ' ', rest: a.trigger === 'owner' ? m.assistant_page_act_by_you({ text: where }) : where, hi: true };
  }
  if (a.summary) return { lead: m.assistant_summary_label(), sep: dot, rest: a.cards ? cardsText(a.cards) : '', hi: false };
  if (a.actions.length) return { lead: m.assistant_page_act_used(), sep: ' ', rest: [...new Set(a.actions.map((x) => x.tool))].join(', '), hi: true };
  if (a.posted) return { lead: m.assistant_page_act_posted(), sep: dot, rest: a.cards ? cardsText(a.cards) : '', hi: false };
  const read = readWhat(a.integrations_read.map(appName), a.sessions_read);
  return { lead: m.assistant_page_act_quiet(), sep: dot, rest: read ? m.assistant_page_act_read({ what: read }) : '', hi: false };
}

const startOfDay = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
/** A data, quantos dias ela está de hoje (negativo no passado) e a hora "HH:MM"; `null` com data torta. */
export function relativeDayTime(at: string, now = new Date()): { date: Date; days: number; time: string } | null {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return null;
  // Arredonda: a troca de horário de verão deixa um dia com 23 ou 25 horas.
  return { date, days: Math.round((startOfDay(date) - startOfDay(now)) / 86_400_000), time: hhmm(date) };
}

/** "11:00" hoje, "ontem", ou o dia da semana. */
export function activityTime(at: string, now = new Date()): string {
  const r = relativeDayTime(at, now);
  if (!r) return '';
  if (r.days === 0) return r.time;
  return r.days === -1 ? m.assistant_page_yesterday() : weekdayName(r.date.getDay());
}

/** O quando da pendência: "14:12" hoje, "ontem 14:12", "amanhã 09:00", "seg 14:12" na semana; mais longe, dia e mês. */
export function pendingWhen(at: string, now = new Date()): string {
  const r = relativeDayTime(at, now);
  if (!r) return '';
  if (r.days === 0) return r.time;
  if (r.days === -1) return m.assistant_pending_when_yesterday({ time: r.time });
  if (r.days === 1) return m.assistant_pending_when_tomorrow({ time: r.time });
  if (Math.abs(r.days) < 7) return `${weekdayName(r.date.getDay())} ${r.time}`;
  return r.date.toLocaleDateString(getLocale(), { day: '2-digit', month: '2-digit' });
}

type DayKey = Exclude<keyof AssistantDay, 'date'>;
/** Soma da semana e as barras de cada dia, de 0 a 1 contra o maior dia. */
export function weekStat(days: readonly AssistantDay[], key: DayKey, sub?: DayKey) {
  const values = days.map((d) => d[key]);
  const max = Math.max(0, ...values);
  const total = (k: DayKey) => days.reduce((sum, d) => sum + d[k], 0);
  return { value: total(key), sub: sub ? total(sub) : 0, bars: values.map((v) => (max ? v / max : 0)) };
}

/** Ícone da máquina pelo nome: notebook vira laptop, o resto monitor. */
export const machineIcon = (...names: string[]) => (/note|book|laptop/i.test(names.join(' ')) ? 'Laptop' as const : 'Monitor' as const);

/** Ligar vale para todas: liga na máquina que recebe o interruptor (`assistantBetaMachine`: a dona; sem ela, a ativa;
 *  sem ela, a primeira), com o Beta ligado antes, porque fora dele a máquina não roda. Manda só o `enabled` (na máquina
 *  anterior à API 48, com o que ela tem gravado): o resto da configuração já está nela. */
export async function turnOnAssistant(target: AssistantPlace | null): Promise<void> {
  if (!target) throw new Error(m.assistant_page_none());
  if (target.status.settings.beta !== true) await putAssistantBeta(target.server, true);
  await putAssistantSettings(target.server, assistantSettingsBody(target.status.settings, { enabled: true }));
}

/** Desligar vale para todas: desliga em cada máquina com ele ligado. A que falha ou não respondeu não trava as outras e
 *  aparece no erro, porque lá ele pode continuar ligado. */
export async function turnOffAssistant(found: AssistantDiscovery): Promise<void> {
  const on = found.answers.flatMap((a) => (a.status?.settings.enabled ? [{ server: a.server, settings: a.status.settings }] : []));
  const results = await Promise.allSettled(on.map((a) => putAssistantSettings(a.server, assistantSettingsBody(a.settings, { enabled: false }))));
  const failed = [
    ...results.flatMap((r, i) => (r.status === 'rejected' ? [machineReason(on[i].server.label, r.reason)] : [])),
    ...found.unknown.map((s) => s.label),
  ];
  if (failed.length) throw new Error(m.assistant_page_off_failed({ machines: failed.join(', ') }));
}

// Da máquina, não da configuração: o Beta e as notas ficam onde estão, e ligar é a própria troca.
// `engines` e a voz da ligação citam contas desta máquina: na outra elas não existem, e o PUT da voz com a conta que
// falta é recusado. Os vigiados, os avisos e a ligação ao dono são do número de agente desta máquina, que não vai junto.
const NOT_CARRIED = new Set(['beta', 'notes', 'enabled', 'enabled_at', 'configured', 'engines', 'call_voice', 'call_voice_account',
  'watched_contacts', 'whatsapp_notify', 'call_owner_urgent']);
/** O que a troca de máquina leva da dona: o que a escolhida também conhece (campo que ela não tem seria recusado), menos
 *  o que é da máquina. */
export const carriedSettings = (settings: AssistantSettings, target: AssistantSettings): AssistantSettingsInput =>
  Object.fromEntries(Object.entries(settings)
    .filter(([k, v]) => v !== undefined && !NOT_CARRIED.has(k) && k in target)) as AssistantSettingsInput;
/** Troca de máquina: Beta ligado na escolhida se preciso, desliga a dona e liga a escolhida com a configuração dela. */
export async function moveAssistant(from: AssistantPlace, settings: AssistantSettings, to: AssistantPlace): Promise<void> {
  const carry = carriedSettings(settings, to.status.settings);
  // Fora do Beta a escolhida não roda: liga antes, e a falha aqui ainda não mexeu em nada.
  if (to.status.settings.beta !== true) await putAssistantBeta(to.server, true);
  // Desliga a dona primeiro; senão ela, ligada antes, continuaria vencendo.
  await putAssistantSettings(from.server, assistantSettingsBody(settings, { enabled: false }));
  try { await putAssistantSettings(to.server, assistantSettingsBody(to.status.settings, { ...carry, enabled: true })); }
  catch (e) {
    // A escolhida recusou: religa a dona; se nem isso passar, o aviso diz que ele ficou desligado.
    await putAssistantSettings(from.server, assistantSettingsBody(settings, { enabled: true })).catch(() => { throw new Error(m.assistant_settings_move_left_off()); });
    throw e;
  }
}
