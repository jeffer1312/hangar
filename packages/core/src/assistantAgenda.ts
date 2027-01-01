// Os compromissos de hoje da Agenda ligada na máquina do Assistente (`GET /api/assistant/agenda`).
import { apiFetchForServer } from './api';
import { taskDateParts } from './scheduledTasks';
import type { Server } from './servers';

/** `start` e `end`: RFC 3339 com fuso. */
export interface AssistantAgendaEvent { id: string; title: string | null; start: string | null; end: string | null; all_day: boolean }
/** `missing`: nenhuma Agenda ligada na máquina; `excluded`: há, mas fora do que o Assistente usa. `day`: o dia lido, em `time_zone`. */
export interface AssistantAgenda { state: 'ready' | 'missing' | 'excluded'; day: string; time_zone: string; events: AssistantAgendaEvent[] }

/** `ASSISTANT_AGENDA_API`. `fresh`: lê de novo, em vez do que a máquina guardou há pouco. A máquina ainda pergunta à Google: a demora não quer
 * dizer que ela caiu. */
export const getAssistantAgenda = (server: Server, fresh = false) =>
  apiFetchForServer<AssistantAgenda>(server, `/api/assistant/agenda${fresh ? '?fresh=1' : ''}`, undefined, 30_000, false, undefined, 'network');

/** Os que ainda não terminaram; sem hora de término, não dá para dizer que acabou. */
export const agendaLeft = (events: readonly AssistantAgendaEvent[], now: number) => events.filter((e) => e.all_day || !(Date.parse(e.end ?? '') <= now));

/** O dia lido ainda é hoje na máquina. Fuso que o aparelho não conhece: fica valendo o que foi lido. */
export function isAgendaToday({ day, time_zone }: Pick<AssistantAgenda, 'day' | 'time_zone'>, now: number): boolean {
  try { return taskDateParts(new Date(now).toISOString(), time_zone).date.split('/').reverse().join('-') === day; } catch { return true; }
}

/** O que diz quando é: a hora de começar; a de terminar, no que começou antes de hoje; ou o dia todo, também no que só cobre o de hoje inteiro.
 * Hoje, aqui, é o do aparelho, como as horas que ele mostra. */
export function agendaWhen({ start, end }: Pick<AssistantAgendaEvent, 'start' | 'end'>, now: number): 'all_day' | { from: string } | { until: string } {
  if (!start) return 'all_day';
  const today = new Date(now).setHours(0, 0, 0, 0);
  const tomorrow = new Date(today);
  tomorrow.setDate(tomorrow.getDate() + 1);
  const from = Date.parse(start);
  if (end && from <= today && Date.parse(end) >= tomorrow.getTime()) return 'all_day';
  return end && from < today ? { until: end } : { from: start };
}
