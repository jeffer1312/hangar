import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureLocale, type SubagentRun } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { actionText } from './ActivityParts';
import { endClock, liveAction } from './SubagentRows';

const doing = (name: string, target: string) =>
  actionText(liveAction({ agentId: 'a', agentType: null, prompt: null, startedAt: '', updatedAt: '', mtime: 1, toolCalls: 1, tools: [], recent: [{ name, target }], lastText: '' } satisfies SubagentRun));

beforeEach(() => {
  configureLocale({ getLocale: () => 'pt' });
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 9, 17, 12, 0, 0));
});
afterEach(() => { vi.useRealTimers(); });

it.each([
  ['Read', '/srv/app/voice.rs', m.current_tool_read, 'voice.rs'],
  // O nome minúsculo é o do Pi: a família é a mesma.
  ['read', '/srv/app/voice.rs', m.current_tool_read, 'voice.rs'],
  ['Bash', 'cd /srv && cargo check 2>&1 | tail -5', m.current_tool_run, 'cargo check'],
  ['WebFetch', 'https://docs.test/guia?token=x', m.current_tool_web, 'docs.test'],
] as const)('%s %s diz o que faz com o alvo curto', (name, target, label, shown) => {
  expect(doing(name, target)).toBe(label({ target: shown }));
});

it('quem delega não despeja o pedido inteiro na linha', () => {
  expect(doing('Agent', 'Leia o arquivo e resuma cada seção dele')).toBe(m.current_tool_agent_bare());
});

it('a hora do fim leva a data quando não é de hoje', () => {
  expect(endClock(new Date(2026, 9, 17, 9, 5).getTime())).toBe('09:05');
  expect(endClock(new Date(2026, 9, 16, 23, 59).getTime())).toBe('16/10 23:59');
});
