import { expect, it } from 'vitest';
import { summarizeToolInput, summarizeToolResult, terminalFoldKind } from './format';
import fixtures from './liteCall.fixtures.json';
import type { ChatEvent } from './types';

const cases = fixtures.cases as unknown as { name: string; whole: ChatEvent[]; cut: ChatEvent[] }[];

it.each(cases)('a linha fechada diz o mesmo com a chamada inteira e a cortada: $name', ({ whole, cut }) => {
  const row = ([use, result]: ChatEvent[]) => ({
    kind: terminalFoldKind(use.tool_name, use.tool_input),
    target: summarizeToolInput(use.tool_name, use.tool_input),
    outcome: summarizeToolResult(result, use.tool_name),
  });
  expect(row(cut)).toEqual(row(whole));
});
