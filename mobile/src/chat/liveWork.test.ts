import { expect, test } from 'vitest';
import type { ChatEvent, ToolFamily } from '@hangar/core';
import orb from '../../../packages/core/src/workingOrb.fixtures.json';
import { subagentRunning, turnStart, workActivity, workingLabel } from './liveWork';

test('rótulo do terminal: texto, o tempo que o terminal já conta e os tokens', () => {
  expect(workingLabel('Sketching… (6s · esc to interrupt)')).toEqual({ text: 'Sketching…', elapsed: '6s', detail: null });
  expect(workingLabel('Bash: T=$(grep x) | tr … (5m 11s · ↓ 5.5k tokens · thought for 50s)'))
    .toEqual({ text: 'Bash: T=$(grep x) | tr …', elapsed: '5m 11s', detail: '↓ 5.5k tokens' });
  expect(workingLabel('Running… (12s · ctrl+b to run in background)')).toEqual({ text: 'Running…', elapsed: '12s', detail: null });
  expect(workingLabel('Moonwalking… (1m 29s · ↓ 6.0k tokens)')).toEqual({ text: 'Moonwalking…', elapsed: '1m 29s', detail: '↓ 6.0k tokens' });
  expect(workingLabel('Writing tests…')).toEqual({ text: 'Writing tests…', elapsed: null, detail: null });
  expect(workingLabel('Running (esc to interrupt)')).toEqual({ text: 'Running', elapsed: null, detail: null });
  expect(workingLabel(null)).toEqual({ text: null, elapsed: null, detail: null });
});

// A regra que o app de PC também confere.
test.each(orb.activities)('movimento da bolinha: $tool, respondendo $writing', ({ tool, writing, activity }) => {
  expect(workActivity(tool as ToolFamily | null, writing)).toBe(activity);
});

test('movimento da bolinha: família que o app não conhece é pensar', () => {
  expect(workActivity('nova' as ToolFamily, true)).toBe('think');
});

test('começo do turno: o mais novo entre o envio gravado e a virada vista; fila não conta', () => {
  const ev = (id: string, ts: number): ChatEvent => ({ id, kind: 'user_msg', text: 'x', ts });
  expect(turnStart([ev('u1', 100)], null)).toBe(100_000);
  expect(turnStart([ev('u1', 100)], 150_000)).toBe(150_000);
  expect(turnStart([ev('u1', 100), ev('queued-1', 200)], null)).toBe(100_000);
  expect(turnStart([], null)).toBeNull();
});

test('subagente: o próprio arquivo vence o pai; ilegível não afirma estado', () => {
  expect(subagentRunning({ finished: true }, true)).toBe(false);
  expect(subagentRunning({}, false)).toBe(false);
  expect(subagentRunning({}, null)).toBeNull();
  expect(subagentRunning({ ilegivel: true, finished: false }, true)).toBeNull();
});
