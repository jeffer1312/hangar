import { expect, it } from 'vitest';
import * as m from './paraglide/messages';
import { taskCardFrequency } from './taskCard';

it('diz quando a tarefa roda e não inventa para o horário que não conhece', () => {
  const interval = (minutes: number) => taskCardFrequency({ source: 'schedule', schedule: { kind: 'interval', minutes } });
  expect(interval(1)).toBe(m.task_card_every_minute());
  expect(interval(60)).toBe(m.task_card_every_hour());
  expect(interval(180)).toBe(m.task_card_every_hours({ hours: 3 }));
  expect(interval(90)).toBe(m.task_card_every_minutes({ minutes: 90 }));
  expect(taskCardFrequency({ source: 'schedule', schedule: { kind: 'weekly', time: '08:00', weekdays: [0, 1, 2, 3, 4, 5, 6] } })).toBe(m.task_card_every_day({ time: '08:00' }));
  expect(taskCardFrequency({ source: 'schedule', schedule: { kind: 'weekly', time: '08:00', weekdays: [1, 3] } }))
    .toBe(m.task_card_weekly({ days: [m.scheduled_weekday_mon(), m.scheduled_weekday_wed()].join(', ').toLowerCase(), time: '08:00' }));
  expect(taskCardFrequency({ source: 'webhook' })).toBe(m.task_card_service());
  expect(taskCardFrequency({ source: 'schedule', schedule: { kind: 'lunar' } })).toBeNull();
});
