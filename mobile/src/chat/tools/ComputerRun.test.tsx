// @vitest-environment happy-dom
import { act, createElement, type ComponentProps } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ChatEvent, EtapaFerramenta } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { projectConversation } from '../conversationProjection';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({ read: vi.fn<(name: string, id: string) => Promise<unknown>>() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<object>(), getToolProgress: api.read }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../stores/servers', () => ({ useServers: (select: (state: unknown) => unknown) => select({ servers: [{ id: 'a' }] }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

const { ComputerRun, openComputerRuns } = await import('./ComputerRun');

const TOOL = 'mcp__hangar-computer-control__objetivo';
let count = 0;
const call = (id = `toolu_${++count}`): ChatEvent => ({ id: `use-${id}`, kind: 'tool_use', tool_use_id: id, tool_name: TOOL,
  tool_input: { texto: 'conferir a saúde', alvo: 'DELPHI-02' } });
const answer = (use: ChatEvent, text: string, ts = 134): ChatEvent => ({ id: `r-${use.id}`, kind: 'tool_result', tool_use_id: use.tool_use_id, result: text, ts });
const line = (t: number, extra: Partial<EtapaFerramenta>): EtapaFerramenta => ({ t, message: '', ...extra });
const CONNECTING = line(100, { phase: 'connecting', age_s: 19 });
const CLICKS = ['um', 'dois', 'três', 'quatro', 'cinco', 'seis'].map((target, i) => line(105 + i, { action: 'click', target }));

const roots: Root[] = [];
beforeEach(() => { vi.useFakeTimers(); api.read.mockReset(); });
afterEach(() => {
  act(() => { for (const root of roots.splice(0)) root.unmount(); });
  vi.useRealTimers();
});

async function show(use: ChatEvent, extra: Partial<ComponentProps<typeof ComputerRun>> = {}) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  const onOpen = vi.fn();
  const base = { use, result: null, live: true, sessionName: 'sess', serverId: 'a', onOpen, fallback: createElement('i', null, 'cartão comum') };
  const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  const render = async (next: Partial<ComponentProps<typeof ComputerRun>> = {}) => {
    act(() => root.render(createElement(ComputerRun, { ...base, ...extra, ...next })));
    // A leitura começa depois do desenho: a resposta dela chega aqui.
    await wait(0);
  };
  await render();
  const button = (text: string) => [...container.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent ?? '').includes(text))!;
  const press = (text: string) => act(() => button(text).click());
  return { root, text: () => container.textContent ?? '', button, press, wait, render, onOpen };
}

it('rodando, mostra as etapas, a fase de agora e o tempo que corre pelo relógio do servidor', async () => {
  api.read.mockResolvedValue([CONNECTING, line(113, { action: 'window', target: 'Hangar' }), line(118, { phase: 'reading' })]);
  const view = await show(call());
  for (const piece of [m.computer_run_live(), 'DELPHI-02', 'conferir a saúde', m.computer_did_window(), 'Hangar', '0:13', '0:19', m.computer_phase_reading()]) {
    expect(view.text()).toContain(piece);
  }
  // A primeira fase é o começo da contagem, nunca uma etapa.
  expect(view.text()).not.toContain(m.computer_phase_connecting());
  await view.wait(2000);
  expect(view.text()).toContain('0:21');
  expect(api.read).toHaveBeenCalledTimes(2);
});

it('antes da primeira resposta já aparece conectando, e a resposta vazia de mais de um ciclo cai no cartão comum', async () => {
  api.read.mockResolvedValue([]);
  const view = await show(call());
  expect(view.text()).toContain(m.computer_phase_connecting());
  await view.wait(2000);
  expect(view.text()).toBe('cartão comum');
});

it('a lista longa mostra as quatro últimas e o toque abre o resto', async () => {
  api.read.mockResolvedValue([CONNECTING, ...CLICKS, line(120, { phase: 'reading' })]);
  const view = await show(call());
  expect(view.text()).not.toContain('dois');
  expect(view.text()).toContain('três');
  view.press(m.computer_run_earlier({ n: 2 }));
  expect(view.text()).toContain('dois');
});

it('acabou bem: recolhe numa linha, abre no toque e não lê de novo quando a linha volta à tela', async () => {
  api.read.mockResolvedValue([CONNECTING, ...CLICKS.slice(0, 4), line(130, { phase: 'reading' })]);
  const use = call();
  const view = await show(use);
  const result = answer(use, 'concluído: ok');
  await view.render({ result, live: false });
  expect(view.text()).toContain(m.computer_run_done());
  expect(view.text()).toContain(`${m.computer_run_actions({ n: 4 })} · 34s`);
  expect(view.text()).not.toContain('quatro');
  view.press(m.computer_run_done());
  expect(view.text()).toContain('quatro');
  view.press(m.computer_run_see_answer());
  expect(view.onOpen).toHaveBeenCalledExactlyOnceWith(use);

  const reads = api.read.mock.calls.length;
  act(() => { roots.splice(roots.indexOf(view.root), 1); view.root.unmount(); });
  const back = await show(use, { result, live: false });
  await back.wait(4000);
  expect(back.text()).toContain('quatro');
  expect(api.read).toHaveBeenCalledTimes(reads);
});

it('parou: continua aberto com o motivo; sem resposta nenhuma, sem a linha do motivo', async () => {
  api.read.mockResolvedValue([CONNECTING, CLICKS[0]]);
  const use = call();
  const view = await show(use, { result: answer(use, 'parou: a janela fechou\n1. x', 152), live: false });
  expect(view.text()).toContain(m.computer_run_stopped());
  expect(view.text()).toContain(m.computer_run_stop_reason({ reason: 'a janela fechou' }));
  expect(view.text()).toContain('0:52');
  view.press(m.computer_run_stopped());
  expect(view.text()).not.toContain('a janela fechou');

  const interrupted = await show(call(), { live: false });
  expect(interrupted.text()).toContain(m.computer_run_stopped());
  expect(interrupted.text()).toContain('um');
  expect(interrupted.text()).not.toContain(m.computer_run_stop_reason({ reason: '' }).trim());
});

it('servidor que não separa as etapas fica no cartão comum, sem mostrar o outro antes', async () => {
  let respond = (_steps: EtapaFerramenta[]) => {};
  api.read.mockImplementation(() => new Promise((resolve) => { respond = resolve; }));
  const use = call();
  const view = await show(use, { result: answer(use, 'concluído: ok'), live: false });
  expect(view.text()).toBe('');
  await act(async () => respond([line(100, {})]));
  expect(view.text()).toBe('cartão comum');
});

it('erro de rede mantém o que já tinha e tenta no ciclo seguinte', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  api.read.mockResolvedValueOnce([CONNECTING, CLICKS[0], line(110, { phase: 'reading' })]).mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValue([CONNECTING, CLICKS[0], CLICKS[1], line(112, { phase: 'reading' })]);
  const view = await show(call());
  await view.wait(2000);
  expect(view.text()).toContain('um');
  expect(view.text()).not.toContain('dois');
  await view.wait(2000);
  expect(view.text()).toContain('dois');
});

it('só as chamadas do turno atual ainda sem resultado contam como rodando', () => {
  const [old, finished, running] = [call(), call(), call()];
  const events: ChatEvent[] = [old, { id: 'u', kind: 'user_msg', text: 'de novo' }, finished, answer(finished, 'ok'), running];
  const { rows } = projectConversation(null, { events, eventsRevision: 0, pref: 'tudo', merge: false, everyRun: true, tasksEnabled: false, pagesEnabled: true, running: new Set<string>() });
  expect(openComputerRuns(rows, events)).toEqual([running.tool_use_id]);
  // O recado oculto na conversa também encerra o turno: as linhas não o têm, os eventos sim.
  expect(openComputerRuns(rows, [...events, { id: 'h', kind: 'user_msg', text: 'recado oculto' }])).toEqual([]);
});

it('em toda pele a chamada fica fora da dobra, rodando ou não, e o resultado redesenha só a linha dela', () => {
  const read = (id: string): ChatEvent => ({ id, kind: 'tool_use', tool_use_id: id, tool_name: 'Read', tool_input: { file_path: `/${id}` } });
  const run = call();
  const events = [read('one'), run, read('two')];
  // Terminal e Claude Desktop agrupam toda sequência; a Árvore junta tudo; Clássico e Chips, a partir de três.
  for (const [everyRun, merge] of [[true, false], [false, true], [false, false]] as const) {
    const input = { eventsRevision: 0, pref: 'tudo' as const, merge, everyRun, tasksEnabled: false, pagesEnabled: true, running: new Set<string>() };
    const live = projectConversation(null, { ...input, events });
    expect(live.data.map((row) => row.type)).toEqual(['fold', 'computer', 'fold']);
    const done = projectConversation(live, { ...input, events: [...events, answer(run, 'concluído: ok')] });
    expect(done.data.map((row) => row === live.data[done.data.indexOf(row)])).toEqual([true, false, true]);
    expect(done.data[1].resultOf?.(run)?.result).toBe('concluído: ok');
  }
});
