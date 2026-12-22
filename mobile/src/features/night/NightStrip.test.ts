import { expect, it, vi } from 'vitest';
import { nightDuration } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('sonner-native', () => ({ toast: Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }), Toaster: () => null }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers: [] }) } }));

import { nightClock } from './model';
import { nightStripTexts } from './NightStrip';

const NOW = 1_800_000_000;

it('conta o que falta pelo relógio da máquina e diz quantas sessões seguem', () => {
  const night = { endsAt: NOW + 3700, skew: 100, sessions: 4 };
  const time = nightDuration(3600);
  expect(nightStripTexts(night, NOW * 1000)).toEqual({ title: m.night_until_long({ time: nightClock(NOW + 3700) }), detail: m.night_left_sessions({ time, count: 4 }) });
  expect(nightStripTexts({ ...night, sessions: 1 }, NOW * 1000).detail).toBe(m.night_left_session({ time }));
  expect(nightStripTexts({ ...night, sessions: 0 }, NOW * 1000).detail).toBe(m.night_left({ time }));
});

it('ligado sem hora de fim conhecida: só o nome do modo', () => {
  expect(nightStripTexts({ endsAt: null, skew: 0, sessions: 0 }, NOW * 1000)).toEqual({ title: m.night_title(), detail: '' });
});
