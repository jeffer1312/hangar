import { afterEach, expect, it } from 'vitest';
import { publishOpenSubagents, useOpenSubagents } from './openSubagents';

const chat = { serverId: 'srv', name: 'chat' };
const shown = () => useOpenSubagents.getState().byKey['srv::chat']?.at(-1)?.open;
afterEach(() => useOpenSubagents.setState({ byKey: {} }));

it('a mesma conversa montada duas vezes: fechar uma não apaga o que a outra publicou', () => {
  const first = {};
  const second = {};
  publishOpenSubagents(chat, { loaded: true, count: 1, since: null }, first);
  publishOpenSubagents(chat, { loaded: true, count: 2, since: null }, second);
  expect(shown()?.count).toBe(2);
  publishOpenSubagents(chat, null, second);
  expect(shown()?.count).toBe(1);
  publishOpenSubagents(chat, null, second);
  expect(shown()?.count).toBe(1);
  publishOpenSubagents(chat, null, first);
  expect(useOpenSubagents.getState().byKey).toEqual({});
});
