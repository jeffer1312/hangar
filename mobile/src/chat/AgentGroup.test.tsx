// @vitest-environment happy-dom
import { act, createElement, useEffect } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AppState, type AppStateStatus } from 'react-native';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { agentIdentities, projectSubagentActivity, type Activity, type AgentRun, type ChatEvent, type CodexSubagents, type SubagentRun } from '@hangar/core';
import { AgentGroup, AgentRunsContext, RunningAgents } from './AgentGroup';
import { useAgentSubagents } from '../features/activity/useAgentSubagents';
import { ScrollWatch } from '../ui/onScreen';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const api = vi.hoisted(() => ({ getSubagents: vi.fn(), registrarDiag: vi.fn() }));
const route = vi.hoisted(() => ({ focused: true }));
const server = vi.hoisted(() => ({ id: 'a', label: 'A', baseUrl: 'https://a.test', token: 'token-a' }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), ...api }));
vi.mock('expo-router', () => ({ useFocusEffect: (effect: () => void | (() => void)) => useEffect(() => route.focused ? effect() : undefined, [effect, route.focused]) }));
vi.mock('../stores/servers', () => ({ useServers: (select: (state: unknown) => unknown) => select({ servers: [server] }) }));
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
const motion = vi.hoisted(() => ({ reduced: true }));
vi.mock('react-native-reanimated', async (original) => ({
  ...await original<typeof import('react-native-reanimated')>(), useReducedMotion: () => motion.reduced }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));

const agent: AgentRun = { id: 'launch', kind: 'agent', description: 'Conferir tela', subagentType: 'Explore', model: 'opus', prompt: 'Conferir a tela', running: true };
const sub: SubagentRun = { agentId: 'sub-1', agentType: 'Explore', prompt: agent.prompt ?? null, startedAt: '', updatedAt: '', mtime: 1, toolCalls: 0, tools: [], recent: [], lastText: '', events: [], model: 'gpt-6.1-sol' };
const roots: Root[] = [];
const onOpen = vi.fn();
function LiveGroup({ agents, events }: { agents: AgentRun[]; events: ChatEvent[] }) {
  const { subs, error, retry } = useAgentSubagents('a', 'sess', true, 'conversation');
  const ids = agentIdentities(events);
  return createElement(AgentRunsContext.Provider, { value: { subs, error, retry, onOpen,
    runs: agents.map((run) => ({ ...run, agentId: ids.get(run.id) })), resultOf: (id) => events.find((ev) => ev.kind === 'tool_result' && ev.tool_use_id === id) } },
  createElement(RunningAgents, { held: [], running: agents, count: agents.length, since: null, working: true }));
}
const toggles = (el: HTMLElement) => [...el.querySelectorAll<HTMLButtonElement>('button[aria-expanded]')];
const states = (el: HTMLElement) => toggles(el).map((button) => button.getAttribute('aria-expanded'));
/** O grupo aberto com a primeira linha aberta: é nela que o modelo aparece. */
async function mount(agents = [agent], events: ChatEvent[] = []) {
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  const render = () => act(async () => root.render(createElement(LiveGroup, { agents, events })));
  await render();
  await act(async () => toggles(el)[0].click());
  await act(async () => toggles(el)[1].click());
  return { el, render };
}
beforeEach(() => {
  vi.clearAllMocks();
  vi.useFakeTimers();
  route.focused = true;
  motion.reduced = true;
  api.getSubagents.mockResolvedValue([]);
});
afterEach(async () => {
  for (const root of roots.splice(0)) await act(async () => root.unmount());
  vi.useRealTimers();
});

it('mostra o apelido pedido antes da descoberta', async () => {
  const { el } = await mount();
  expect(el.textContent).toContain('opus');
});

const call = (id: string): ChatEvent => ({ id: `e-${id}`, kind: 'tool_use', tool_name: 'Agent', tool_use_id: id, ts: 10, tool_input: { description: `Tarefa ${id}` } });
const ended = (id: string, result: string, is_error = false): ChatEvent => ({ id: `r-${id}`, kind: 'tool_result', tool_use_id: id, ts: 83, result, is_error });
const run = (id: string, running: boolean): AgentRun => ({ ...agent, id, description: `Tarefa ${id}`, prompt: undefined, running, ts: 10 });
async function show(node: 'running' | 'ended', runs: AgentRun[], results: ChatEvent[]) {
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  const held = runs.map(({ id }) => call(id));
  const live = runs.filter((item) => item.running);
  await act(async () => root.render(createElement(AgentRunsContext.Provider, { value: {
    runs, subs: [], error: '', onOpen, resultOf: (id) => results.find((ev) => ev.tool_use_id === id),
  } }, node === 'running' ? createElement(RunningAgents, { held, running: live, count: live.length, since: 10, working: false })
    : createElement(AgentGroup, { parts: held }))));
  return el;
}

it.each(['running', 'ended'] as const)('o grupo nasce fechado, mesmo com falha, e aberto mostra a que falhou: %s', async (node) => {
  const runs = [run('1', false), run('2', false), run('3', node === 'running')];
  const el = await show(node, runs, [ended('1', 'Achei os três pontos. Resto.'), ended('2', 'limite de uso\nlog', true),
    ...(node === 'ended' ? [ended('3', 'Pronto.')] : [])]);
  expect(states(el)).toEqual(['false']);
  expect(el.textContent).not.toContain('Tarefa');
  await act(async () => toggles(el)[0].click());
  expect(states(el)).toEqual(['true', 'false', 'true', 'false']);
  expect(el.textContent).toContain('Achei os três pontos.');
  expect(el.textContent).toContain('limite de uso');
  expect(el.textContent).not.toContain('log');
});

it('a linha de segundo plano para com o fim da conversa fora da tela, e volta com ele', async () => {
  motion.reduced = false;
  const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: (cb: (x: number, y: number, w: number, h: number) => void) => void };
  let y = 100;
  proto.measureInWindow = (cb) => cb(0, y, 300, 2);
  const checks = new Set<() => void>();
  const subscribe = (check: () => void) => { checks.add(check); return () => { checks.delete(check); }; };
  const scroll = (to: number) => act(async () => { y = to; checks.forEach((check) => check()); });
  try {
    const el = document.createElement('div');
    const root = createRoot(el);
    roots.push(root);
    await act(async () => root.render(createElement(ScrollWatch.Provider, { value: { subscribe } },
      createElement(RunningAgents, { held: [], running: [run('1', true)], count: 1, since: null, working: false }))));
    const line = el.querySelector('[testid="subagents-running-line"]')!;
    // O mock do react-native não mede: a largura entra pelo handler que o React guardou no nó.
    const props = Object.entries(line).find(([key]) => key.startsWith('__reactProps'))![1] as { onLayout: (e: unknown) => void };
    await act(async () => props.onLayout({ nativeEvent: { layout: { width: 300 } } }));
    expect(line.childElementCount).toBe(1);
    await scroll(5000);
    expect(line.childElementCount).toBe(0);
    await scroll(100);
    expect(line.childElementCount).toBe(1);
  } finally {
    delete proto.measureInWindow;
  }
});

it('uma linha aberta por vez, e a fechada pela pessoa não reabre sozinha', async () => {
  const el = await show('ended', [run('1', false), run('2', false)], [ended('1', 'Pronto.'), ended('2', 'erro', true)]);
  await act(async () => toggles(el)[0].click());
  await act(async () => toggles(el)[1].click());
  expect(states(el)).toEqual(['true', 'true', 'false']);
  await act(async () => toggles(el)[1].click());
  expect(states(el)).toEqual(['true', 'false', 'false']);
});

it('"Abrir conversa" leva ao subagente achado e, sem ele, à lista', async () => {
  api.getSubagents.mockResolvedValue([sub]);
  const { el } = await mount();
  const chat = () => el.querySelector<HTMLButtonElement>('button[aria-description]')!;
  await act(async () => chat().click());
  expect(onOpen).toHaveBeenLastCalledWith('sub-1', 'Conferir tela');
  const lone = await show('ended', [run('1', false), run('2', false)], []);
  await act(async () => toggles(lone)[0].click());
  await act(async () => toggles(lone)[1].click());
  await act(async () => lone.querySelector<HTMLButtonElement>('button[aria-description]')!.click());
  expect(onOpen).toHaveBeenLastCalledWith(undefined, 'Tarefa 1');
});

it('troca o apelido pelo modelo real e conserva a linha quando a consulta não muda', async () => {
  api.getSubagents.mockResolvedValue([{ ...sub, prompt: '  CONFERIR\n A TELA  ' }]);
  const { el } = await mount();
  expect(el.textContent).toContain('gpt-6.1-sol');
  expect(el.textContent).not.toContain('opus');
  const row = toggles(el)[1];
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(toggles(el)[1]).toBe(row);
  expect(states(el)).toEqual(['true', 'true']);
  expect(api.getSubagents).toHaveBeenLastCalledWith('sess', server);
});

it.each(['structured', 'text', 'teammate'])('a identidade do resultado vence um prompt repetido: %s', async (source) => {
  api.getSubagents.mockResolvedValue([
    { ...sub, agentId: 'other', model: 'modelo-errado' },
    { ...sub, prompt: 'Outro prompt', model: 'gpt-6-astra' },
  ]);
  const result: ChatEvent = { id: 'result', kind: 'tool_result', tool_use_id: 'launch',
    ...(source === 'structured' ? { bg_agent_id: 'sub-1' } : source === 'teammate'
      ? { bg_agent_id: 'teammate:reviewer', result: 'agent_id: sub-1' }
      : { result: 'Async agent launched. agentId: sub-1' }) };
  const { el } = await mount([agent], [result]);
  expect(el.textContent).toContain('gpt-6-astra');
  expect(el.textContent).not.toContain('modelo-errado');
});

it('não afirma o apelido quando o subagente listado não tem modelo', async () => {
  api.getSubagents.mockResolvedValue([{ ...sub, model: undefined, ilegivel: true }]);
  const { el } = await mount();
  expect(el.textContent).not.toContain('opus');
  expect(el.textContent).not.toContain('gpt-6.1-sol');
});

it('atualiza modelo, mostra erro sem apagar o conhecido e pausa fora de foco', async () => {
  const { el, render } = await mount();
  api.getSubagents.mockResolvedValue([sub]);
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.textContent).toContain('gpt-6.1-sol');
  api.getSubagents.mockRejectedValue(new Error('503'));
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.querySelector('[role="alert"]')).toBeNull();
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.querySelector('[role="alert"]')).not.toBeNull();
  expect(el.textContent).toContain('gpt-6.1-sol');
  const count = api.getSubagents.mock.calls.length;
  route.focused = false;
  await render();
  await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
  expect(api.getSubagents).toHaveBeenCalledTimes(count);
  api.getSubagents.mockResolvedValue([{ ...sub, model: 'gpt-6-astra' }]);
  route.focused = true;
  await render();
  expect(el.textContent).toContain('gpt-6-astra');
  expect(el.querySelector('[role="alert"]')).toBeNull();
});

it('falha da consulta registra a causa original uma vez e mostra o aviso com tentar de novo', async () => {
  api.getSubagents.mockRejectedValue(new Error('HTTP 503 upstream'));
  const { el } = await mount();
  await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
  expect(api.getSubagents.mock.calls.length).toBeGreaterThan(1);
  expect(api.registrarDiag).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    evento: 'activity.subagents_failed', nivel: 'erro', detalhe: 'HTTP 503 upstream' }));
  expect(el.querySelector('[role="alert"]')).not.toBeNull();
  expect(el.querySelector('[role="alert"] + button')).not.toBeNull();
});

it.each(['o prazo vence', 'a rede cai'])('na volta do segundo plano relê sem acusar erro quando %s com o app parado', async (cause) => {
  const listeners = new Set<(state: AppStateStatus) => void>();
  const spy = vi.spyOn(AppState, 'addEventListener').mockImplementation((_type, listener) => {
    listeners.add(listener);
    return { remove: () => { listeners.delete(listener); } } as ReturnType<typeof AppState.addEventListener>;
  });
  const emit = (state: AppStateStatus) => act(async () => {
    Object.assign(AppState, { currentState: state });
    for (const listener of [...listeners]) listener(state);
  });
  try {
    const pending = Promise.withResolvers<SubagentRun[]>();
    api.getSubagents.mockReturnValue(pending.promise);
    const { el } = await mount();
    await emit('background');
    await act(async () => {
      if (cause === 'a rede cai') pending.reject(new Error('fetch failed'));
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(el.querySelector('[role="alert"]')).toBeNull();
    api.getSubagents.mockResolvedValue([sub]);
    await emit('active');
    expect(el.textContent).toContain('gpt-6.1-sol');
    expect(el.querySelector('[role="alert"]')).toBeNull();
  } finally { spy.mockRestore(); }
});

it('permite tentar de novo após timeout e ignora a resposta atrasada anterior', async () => {
  const pending = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(pending.promise);
  const { el } = await mount();
  await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
  expect(el.querySelector('[role="alert"]')).not.toBeNull();
  const retry = el.querySelector<HTMLButtonElement>('[role="alert"] + button');
  expect(retry).not.toBeNull();
  api.getSubagents.mockResolvedValue([{ ...sub, model: 'gpt-6-astra' }]);
  await act(async () => retry!.click());
  expect(el.textContent).toContain('gpt-6-astra');
  await act(async () => pending.resolve([sub]));
  expect(el.textContent).not.toContain('gpt-6.1-sol');
  expect(el.querySelector('[role="alert"]')).toBeNull();
});

it('Codex aguarda a descoberta, acompanha o state e não consulta a lista a cada cinco segundos', async () => {
  function Monitor({ states }: { states: CodexSubagents }) {
    const snapshot = useAgentSubagents('a', 'sess', true, 'conversation', true, states);
    return createElement('output', null, `${snapshot.loaded}:${snapshot.subs[0]?.state ?? ''}`);
  }
  const pending = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(pending.promise);
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  const state = { agent_path: '/root/review', state: 'running' as const, ended_at: null, can_message: false, message_blocked: null };
  const render = (states: CodexSubagents) => act(async () => root.render(createElement(Monitor, { states })));
  await render({ 'sub-1': state });
  expect(el.textContent).toBe('false:');
  await act(async () => pending.resolve([{ ...sub, state: 'running' }]));
  expect(el.textContent).toBe('true:running');
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  expect(api.getSubagents).toHaveBeenCalledTimes(1);
  await render({ 'sub-1': { ...state, state: 'finished', ended_at: 1000 } });
  expect(el.textContent).toBe('true:finished');
  expect(api.getSubagents).toHaveBeenCalledTimes(2);
  api.getSubagents.mockResolvedValue([{ ...sub, state: 'running' }]);
  await render({ 'sub-1': { ...state, state: 'finished', ended_at: 1000 }, other: state });
  expect(api.getSubagents).toHaveBeenCalledTimes(3);
  expect(el.textContent).toBe('true:finished');
});

it('eventos da mesma filha atualizam chamadas e última ferramenta sem polling nem sobreposição', async () => {
  function Monitor({ states }: { states: CodexSubagents }) {
    const { subs } = useAgentSubagents('a', 'sess', true, 'conversation', true, states);
    return createElement('output', null, `${subs[0]?.toolCalls}:${subs[0]?.recent[0]?.target}`);
  }
  api.getSubagents.mockResolvedValue([{ ...sub, state: 'running', toolCalls: 1, recent: [{ name: 'Bash', target: 'pwd' }] }]);
  const el = document.createElement('div');
  const root = createRoot(el); roots.push(root);
  const render = (activity_revision: number) => act(async () => root.render(createElement(Monitor, { states: { 'sub-1': {
    agent_path: '/root/review', activity_revision, state: 'running', ended_at: null, can_message: false, message_blocked: null,
  } } })));
  await render(1);
  expect(el.textContent).toBe('1:pwd');
  const pending = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValueOnce(pending.promise).mockResolvedValue([{ ...sub, state: 'running', toolCalls: 3, recent: [{ name: 'Bash', target: 'cargo check' }] }]);
  await render(2);
  expect(api.getSubagents).toHaveBeenCalledTimes(2);
  await render(3);
  expect(api.getSubagents).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve([{ ...sub, state: 'running', toolCalls: 2 }]));
  expect(api.getSubagents).toHaveBeenCalledTimes(3);
  expect(el.textContent).toBe('3:cargo check');
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  expect(api.getSubagents).toHaveBeenCalledTimes(3);
});

it('Codex tenta novamente após falha inicial e para as consultas ao recuperar', async () => {
  function Monitor() {
    const snapshot = useAgentSubagents('a', 'sess', true, 'conversation', true);
    return createElement('output', null, `${snapshot.loaded}:${snapshot.error ? 'error' : snapshot.subs[0]?.state ?? ''}`);
  }
  api.getSubagents.mockRejectedValueOnce(new Error('offline')).mockResolvedValue([{ ...sub, state: 'finished' }]);
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  await act(async () => root.render(createElement(Monitor)));
  expect(el.textContent).toBe('false:error');
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.textContent).toBe('true:finished');
  const calls = api.getSubagents.mock.calls.length;
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  expect(api.getSubagents).toHaveBeenCalledTimes(calls);
});

it('acompanhamento se recupera do timeout com todos os cartões concluídos e ocultos', async () => {
  function Monitor() {
    const { subs } = useAgentSubagents('a', 'sess', true);
    return createElement('output', null, subs[0]?.state);
  }
  api.getSubagents.mockResolvedValue([{ ...sub, state: 'finished' }]);
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  await act(async () => root.render(createElement(Monitor)));
  expect(el.textContent).toBe('finished');
  expect(el.querySelector('button')).toBeNull();
  const pending = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(pending.promise);
  await act(async () => { await vi.advanceTimersByTimeAsync(20_000); });
  expect(el.textContent).toBe('finished');
  api.getSubagents.mockResolvedValue([{ ...sub, state: 'running' }]);
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.textContent).toBe('running');
  await act(async () => pending.resolve([{ ...sub, state: 'finished' }]));
  expect(el.textContent).toBe('running');
});

it('sem releitura, uma leitura só traz os números de quem já terminou', async () => {
  function Monitor() {
    const { subs } = useAgentSubagents('a', 'sess', true, 'conversation', false, undefined, false);
    return createElement('output', null, subs[0]?.toolCalls);
  }
  api.getSubagents.mockResolvedValue([{ ...sub, state: 'finished', toolCalls: 48 }]);
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  await act(async () => root.render(createElement(Monitor)));
  await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
  expect(el.textContent).toBe('48');
  expect(api.getSubagents).toHaveBeenCalledTimes(1);
});

it('/clear invalida filho do mesmo caminho, inclusive resposta tardia, timeout e desativação', async () => {
  const raw: Activity = { tasks: [], agents: [{ ...agent, agentPath: '/root/review' }], shells: [],
    total: 0, done: 0, inProgress: 0, runningAgents: 1, runningShells: 0 };
  function Monitor({ conversation, enabled }: { conversation: string; enabled: boolean }) {
    const { subs } = useAgentSubagents('a', 'sess', enabled, conversation);
    return createElement('output', null, `${subs[0]?.agentId ?? 'empty'}:${projectSubagentActivity(raw, subs).runningAgents}`);
  }
  const old = { ...sub, agentId: 'old-child', agentPath: '/root/review', state: 'finished' as const };
  api.getSubagents.mockResolvedValue([old]);
  const el = document.createElement('div');
  const root = createRoot(el);
  roots.push(root);
  const render = (conversation: string, enabled = true) => act(async () => root.render(createElement(Monitor, { conversation, enabled })));
  await render('before-clear');
  expect(el.textContent).toBe('old-child:0');
  const oldRequest = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(oldRequest.promise);
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  const newRequest = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(newRequest.promise);
  await render('after-clear');
  expect(el.textContent).toBe('empty:1');
  await act(async () => oldRequest.resolve([old]));
  expect(el.textContent).toBe('empty:1');
  await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
  expect(el.textContent).toBe('empty:1');
  const current = { ...old, agentId: 'new-child', state: 'running' as const };
  api.getSubagents.mockResolvedValue([current]);
  await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
  expect(el.textContent).toBe('new-child:1');
  await act(async () => newRequest.resolve([old]));
  expect(el.textContent).toBe('new-child:1');
  await render('after-clear', false);
  expect(el.textContent).toBe('empty:1');
  const reopened = Promise.withResolvers<SubagentRun[]>();
  api.getSubagents.mockReturnValue(reopened.promise);
  await render('after-clear');
  expect(el.textContent).toBe('empty:1');
  await act(async () => reopened.resolve([current]));
  expect(el.textContent).toBe('new-child:1');
});
