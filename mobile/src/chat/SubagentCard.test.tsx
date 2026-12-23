// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { subagentsCountLabel, type AggSession, type ServerBucket, type SubagentCall } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useAnchors } from '../features/tour/anchors';
import { useSessions } from '../stores/sessions';
import { SubagentCard } from './SubagentCard';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const push = vi.hoisted(() => vi.fn());
vi.mock('expo-router', () => ({ useRouter: () => ({ push }) }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('../stores/servers', () => ({
  useServers: Object.assign((select: (s: { servers: unknown[] }) => unknown) => select({ servers: [] }), { getState: () => ({ servers: [] }), subscribe: () => () => {} }),
}));
vi.mock('../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => createElement('i', { 'data-icon': name }) }));

const NOW = 1_800_000_000;
const call = (name: string, patch: Partial<SubagentCall> = {}): SubagentCall =>
  ({ eventId: `ev-${name}`, name, provider: 'claude', model: 'opus', account: null, ts: NOW - 42, opened: true, later: 0, ...patch });
const row = (name: string, patch: Partial<AggSession> = {}): AggSession => ({
  name, serverId: 's1', serverLabel: 's1', serverColor: '#999', state: 'working', provider: 'claude', model: 'opus', linked_by: 'pai', subagent: true, ...patch,
});
const list = (rows: AggSession[], loaded = true) => act(() => useSessions.setState({
  rows, byServer: [{ server: { id: 's1' }, sessions: rows, error: null, loaded }] as unknown as ServerBucket[],
}));

let host: HTMLDivElement;
let root: Root;
const render = (...calls: SubagentCall[]) => act(() => root.render(createElement(SubagentCard, { serverId: 's1', parent: 'pai', calls })));
const buttons = () => [...host.querySelectorAll('button')];

beforeEach(() => {
  vi.useFakeTimers({ now: NOW * 1000 });
  push.mockClear();
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  useSessions.setState({ rows: [], byServer: [] });
  vi.useRealTimers();
});

it('trabalhando: conta quem trabalha, o tempo anda e o toque abre a conversa dele', () => {
  list([row('rever'), row('buscar', { state: 'idle', last_reply: 'ok', last_reply_at: NOW - 12, conta: 'claude:/h/.claude-casa' })]);
  render(call('rever'), call('buscar'));
  expect(host.textContent).toContain(subagentsCountLabel(2));
  expect(host.textContent).toContain(m.subagent_group_working({ count: 1 }));
  expect(buttons()[0].textContent).toContain('0:42');
  act(() => { vi.advanceTimersByTime(1000); });
  expect(buttons()[0].textContent).toContain('0:43');
  expect(buttons()[1].textContent).toContain('0:30');
  expect(buttons()[1].textContent).toContain('casa');
  expect(buttons()[1].querySelector('[data-icon="Check"]')).not.toBeNull();
  act(() => buttons()[0].click());
  expect(push).toHaveBeenCalledWith('/s/s1/rever');
});

it('esperando o dono: o cabeçalho e a linha dizem, e a linha continua abrindo', () => {
  list([row('rever', { state: 'awaiting_input' }), row('buscar')]);
  render(call('rever'), call('buscar'));
  expect(host.textContent).toContain(m.subagent_group_waiting({ count: 1 }));
  expect(host.textContent).not.toContain(m.subagent_group_working({ count: 1 }));
  expect(buttons()[0].textContent).toContain(m.subagent_row_waiting());
  expect(buttons()).toHaveLength(2);
});

it('encerrado só quando a lista do servidor diz que ele saiu; sem a sessão na lista, não abre', () => {
  list([], false);
  render(call('rever'));
  expect(host.textContent).toContain('Rever');
  expect(host.textContent).not.toContain(m.subagent_row_closed());
  expect(buttons()).toHaveLength(0);
  list([]);
  expect(host.textContent).toContain(m.subagent_row_closed());
  expect(buttons()).toHaveLength(0);
});

it('recém-aberto fica abrindo até aparecer na lista; sem aparecer, vira encerrado', () => {
  list([]);
  render(call('rever', { ts: NOW }));
  expect(host.textContent).toContain(m.subagent_row_opening());
  act(() => { vi.advanceTimersByTime(25_000); });
  expect(host.textContent).toContain(m.subagent_row_closed());
});

it('só o cartão com a dica ligada entra no tour, e sai ao desmontar', () => {
  const show = (tour: boolean) => act(() => root.render(createElement(SubagentCard, { serverId: 's1', parent: 'pai', calls: [call('rever')], tour })));
  show(false);
  expect(useAnchors.getState().onScreen).not.toContain('subagent-group');
  show(true);
  expect(useAnchors.getState().onScreen).toContain('subagent-group');
  act(() => root.render(null));
  expect(useAnchors.getState().onScreen).not.toContain('subagent-group');
});

it('na lista e ainda sem o pedido: diz que abre, sem tempo, e o toque já abre a conversa', () => {
  list([row('rever', { state: 'idle', last_activity: NOW - 40 })]);
  render(call('rever'));
  expect(buttons()[0].textContent).toContain(m.subagent_row_opening());
  expect(buttons()[0].textContent).not.toMatch(/\d:\d\d/);
  act(() => buttons()[0].click());
  expect(push).toHaveBeenCalledWith('/s/s1/rever');
});

it('quem mudou de nome continua na linha da chamada, com o nome de agora, que é o que abre', () => {
  list([row('conferir-rotas', { opened_as: 'rever' })]);
  render(call('rever'));
  expect(buttons()).toHaveLength(1);
  expect(buttons()[0].textContent).toContain('Conferir rotas');
  act(() => buttons()[0].click());
  expect(push).toHaveBeenCalledWith('/s/s1/conferir-rotas');
});

it('nome reusado: a sessão viva é da última chamada, e a de antes aparece encerrada', () => {
  list([row('rever')]);
  render(call('rever', { eventId: 'first', later: 1 }), call('rever'));
  expect(host.textContent).toContain(m.subagent_row_closed());
  expect(buttons()).toHaveLength(1);
  expect(buttons()[0].textContent).not.toContain(m.subagent_row_closed());
});

it('sessão com o mesmo nome aberta por outra não é o subagente desta conversa', () => {
  list([row('rever', { linked_by: 'outra' })]);
  render(call('rever'));
  expect(host.textContent).toContain(m.subagent_row_closed());
});
