import { afterEach, describe, expect, it, vi } from 'vitest';
import { outsideApp, type ConnectedApp, type OutsideAction, type OutsideDeed } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { connectSteps, deedDays, deedIcon, splitCode, usedText } from './model';

const app = (id: string, kind: string, part: Partial<ConnectedApp> = {}): ConnectedApp =>
  ({ id, kind, name: '', address: `app:${id}`, last_seen: null, last_deed: null, notes: [], opened: [], ...part });
const steps = (kind: string, sent: boolean, found: boolean) => connectSteps(outsideApp(kind), kind, sent, found, 'casa');

it('o uso de pouco tempo atrás é agora', () => {
  expect(usedText(app('a', 'muse'), 0)).toBe(m.outside_apps_never_used());
  expect(usedText(app('a', 'muse', { last_seen: 1_000 }), 1_200_000)).toBe(m.outside_apps_used_now());
  expect(usedText(app('a', 'muse', { last_seen: 1_000 }), 4_600_000)).toBe(m.outside_apps_used_ago({ time: m.status_duration_hours({ n: '1' }) }));
});

describe('os três passos', () => {
  it('andam um de cada vez, e achar o Hangar cumpre os dois primeiros', () => {
    const states = (sent: boolean, found: boolean) => steps('muse', sent, found).map((step) => step.state);
    expect(states(false, false)).toEqual(['sending', 'waiting', 'waiting']);
    expect(states(true, false)).toEqual(['done', 'sending', 'waiting']);
    expect(states(false, true)).toEqual(['done', 'done', 'sending']);
  });

  it('cada jeito de conectar tem o seu começo', () => {
    expect(steps('grok', false, false)[0].title).toBe(m.outside_apps_step_copy_message());
    expect(steps('chatgpt', false, false)[0].title).toBe(m.outside_apps_step_copy_address());
    expect(steps('chatgpt', false, false)[0].text).toBe(m.outside_apps_step_address_hint({ machine: 'casa' }));
    expect(steps('claude', true, false)[0].text).toBe(m.outside_apps_step_opened());
  });

  it('quem cola nos ajustes continua vendo onde enquanto espera', () => {
    expect(steps('chatgpt', true, false)[1].text).toContain(m.outside_apps_step_paste_chatgpt());
    expect(steps('muse', true, false)[1].text).toBe(m.outside_apps_step_waiting({ app: 'muse' }));
  });
});

it('o código sai do meio da frase sem perder o resto', () => {
  const [before, after] = splitCode('4821');
  expect(`${before}4821${after}`).toBe(m.outside_apps_allow_body({ code: '4821' }));
});

describe('o que o app fez', () => {
  afterEach(() => { vi.useRealTimers(); });
  const at = (day: number, hour: number) => new Date(2027, 0, day, hour).getTime() / 1000;
  const deed = (id: number, when = 0, action: OutsideAction = 'sent'): OutsideDeed => ({ id, at: when, action, ok: true });
  const ids = (items: readonly OutsideDeed[]) => items.map((one) => one.id);

  it('um grupo por dia, com hoje e ontem pelo nome', () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2027, 0, 5, 15));
    const days = deedDays([deed(5, at(5, 14)), deed(4, at(5, 0)), deed(3, at(4, 23)), deed(2, at(2, 10))]);
    expect(days.map((day) => ids(day.deeds))).toEqual([[5, 4], [3], [2]]);
    expect(days.slice(0, 2).map((day) => day.title)).toEqual([m.media_day_today(), m.media_day_yesterday()]);
    expect(deedDays([])).toEqual([]);
  });

  it('ação de um servidor mais novo leva o ícone geral', () => {
    expect(deedIcon('teleported')).toBe(deedIcon('other'));
    expect(deedIcon('constructor')).toBe(deedIcon('other'));
  });
});
