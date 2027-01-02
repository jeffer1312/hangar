import { intlLocale } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const time = (d: Date) => d.toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });

function sameDay(a: Date, b: Date) {
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

function relativeDay(d: Date): 'today' | 'yesterday' | null {
  const now = new Date();
  if (sameDay(d, now)) return 'today';
  now.setDate(now.getDate() - 1);
  return sameDay(d, now) ? 'yesterday' : null;
}

/** "hoje 11:42", "ontem 22:05" ou a data com a hora. */
export function mediaWhen(ts: number): string {
  const d = new Date(ts * 1000);
  const rel = relativeDay(d);
  if (rel === 'today') return m.media_when_today({ time: time(d) });
  if (rel === 'yesterday') return m.media_when_yesterday({ time: time(d) });
  return m.media_when_date({ date: d.toLocaleDateString(intlLocale(), { day: 'numeric', month: 'short' }), time: time(d) });
}

/** Cabeçalho do grupo do dia: "Hoje", "Ontem" ou a data. */
export function mediaDayTitle(day: number | null): string {
  if (day === null) return m.media_day_undated();
  const d = new Date(day * 1000);
  const rel = relativeDay(d);
  if (rel === 'today') return m.media_day_today();
  if (rel === 'yesterday') return m.media_day_yesterday();
  return d.toLocaleDateString(intlLocale(), { weekday: 'long', day: 'numeric', month: 'long' });
}
