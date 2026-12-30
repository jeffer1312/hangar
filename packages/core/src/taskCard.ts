import { localeAtual } from './i18n';
import * as m from './paraglide/messages';
import type { TaskCard } from './types';

const WEEKDAYS = [m.scheduled_weekday_sun, m.scheduled_weekday_mon, m.scheduled_weekday_tue, m.scheduled_weekday_wed,
  m.scheduled_weekday_thu, m.scheduled_weekday_fri, m.scheduled_weekday_sat];

/** Quando a tarefa roda, para ler ao lado do nome dela; `null` em origem ou horário que este app não conhece. */
export function taskCardFrequency({ source, schedule }: Pick<TaskCard, 'source' | 'schedule'>): string | null {
  if (source === 'webhook') return m.task_card_service();
  if (source !== 'schedule') return null;
  if (schedule?.kind === 'once') return m.task_card_once();
  if (schedule?.kind === 'interval' && schedule.minutes) {
    const { minutes } = schedule;
    if (minutes === 1) return m.task_card_every_minute();
    if (minutes === 60) return m.task_card_every_hour();
    return minutes % 60 ? m.task_card_every_minutes({ minutes }) : m.task_card_every_hours({ hours: minutes / 60 });
  }
  if (schedule?.kind === 'weekly' && schedule.weekdays && schedule.time) {
    const { time, weekdays } = schedule;
    if (weekdays.length === 7) return m.task_card_every_day({ time });
    const days = weekdays.flatMap((day) => WEEKDAYS[day]?.() ?? []).join(', ');
    // O inglês escreve o dia da semana com maiúscula também no meio da frase.
    return m.scheduled_schedule_weekly({ days: localeAtual() === 'en' ? days : days.toLowerCase(), time });
  }
  return null;
}
