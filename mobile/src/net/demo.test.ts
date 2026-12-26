import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AskQuestionPayload, ChatEvent, SessionInfo, StateEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale, overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { DEMO_BASE_URL, _resetDemoForTests, hasDemo, installDemoFetch, isDemoBusy, isDemoReply, isDemoServer, openDemoEventSource } from './demo';
import data from './demoData.json';

const realFetch = globalThis.fetch;
const realGetLocale = getLocale;
const INVOICE = 'total-da-fatura';
const STEP = 1300;

interface Seen { state: StateEvent[]; message: ChatEvent[]; ask_question: (AskQuestionPayload | null)[]; sessions: SessionInfo[][] }

const api = (path: string) => `${DEMO_BASE_URL}/api/sessions${path}`;
const post = (name: string, action: string, body?: unknown) =>
  fetch(api(`/${name}/${action}`), { method: 'POST', body: body ? JSON.stringify(body) : undefined });
const option = (index: number) => ({ kind: 'option', indices: [index], multi: false, labels: [] });

function watch(name: string): Seen & { close(): void } {
  const seen: Seen = { state: [], message: [], ask_question: [], sessions: [] };
  const chat = openDemoEventSource(api(`/${name}/events`));
  const list = openDemoEventSource(api('/events?token=demo'));
  for (const type of ['state', 'message', 'ask_question'] as const) {
    chat.addEventListener(type, (ev) => { (seen[type] as unknown[]).push(JSON.parse(ev.data)); });
  }
  list.addEventListener('sessions', (ev) => { seen.sessions.push(JSON.parse(ev.data)); });
  vi.advanceTimersByTime(0);
  return { ...seen, close: () => { chat.close(); list.close(); } };
}

const row = (seen: Seen, name = INVOICE) => seen.sessions.at(-1)?.find((session) => session.name === name);
const answerFirst = () => post(INVOICE, 'answer', { interaction_id: 'demo-ask', answers: [option(0)] });
const select = (seen: Seen, value: number) => post(INVOICE, 'select', { option: value, interaction_id: seen.state.at(-1)?.interaction_id });

describe('modo demonstração', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    overwriteGetLocale(() => 'pt');
    _resetDemoForTests();
    globalThis.fetch = vi.fn(async () => new Response('rede')) as typeof fetch;
    installDemoFetch();
  });
  afterEach(() => {
    _resetDemoForTests();
    vi.useRealTimers();
    globalThis.fetch = realFetch;
    overwriteGetLocale(realGetLocale);
  });

  it('responde lista e histórico sem ir à rede', async () => {
    const list = await (await fetch(api(''))).json() as SessionInfo[];
    expect(list.find((session) => session.name === INVOICE)?.state).toBe('awaiting_input');
    const history = await (await fetch(api(`/${INVOICE}/history?limit=50`))).json() as ChatEvent[];
    expect(history.length).toBeGreaterThan(0);
    expect(await (await fetch('https://outro.test/x')).text()).toBe('rede');
  });

  it('recusa rota que a demonstração não tem, sem usar 401', async () => {
    const response = await fetch(`${DEMO_BASE_URL}/api/costs`);
    expect(response.status).toBe(404);
    expect(await response.json()).toEqual({ detail: data.pt.unavailable });
  });

  it('reconhece o endereço da demonstração e nenhum outro', () => {
    expect(isDemoServer({ baseUrl: DEMO_BASE_URL })).toBe(true);
    expect(isDemoServer({ baseUrl: `${DEMO_BASE_URL}1` })).toBe(false);
    expect(hasDemo([{ baseUrl: 'http://pc.test:8765' }])).toBe(false);
  });

  it('permitir leva da pergunta aos testes passando, com a lista acompanhando', async () => {
    const seen = watch(INVOICE);
    expect(seen.ask_question[0]?.questions[0].question).toBe(data.pt.ask.question);
    expect(seen.state.at(-1)).toMatchObject({ state: 'awaiting_input', interaction_id: 'demo-ask' });

    expect((await answerFirst()).status).toBe(200);
    expect(seen.ask_question.at(-1)).toBeNull();
    expect(row(seen)?.state).toBe('working');
    expect(isDemoBusy(INVOICE)).toBe(true);

    vi.advanceTimersByTime(STEP);
    expect(row(seen)).toMatchObject({ state: 'awaiting_input', question: data.pt.permission.question, options: data.pt.permission.options });

    await select(seen, 1);
    expect(row(seen)?.state).toBe('working');
    vi.advanceTimersByTime(STEP);
    seen.close();

    expect(row(seen)).toMatchObject({ state: 'idle', last_reply: data.pt.ask.options[0].final });
    expect(seen.message.map((event) => event.kind))
      .toEqual(['user_msg', 'tool_use', 'tool_result', 'tool_use', 'tool_result', 'assistant_msg']);
    expect(isDemoBusy(INVOICE)).toBe(false);
  });

  it('cada opção fecha com a própria frase', async () => {
    const seen = watch(INVOICE);
    await post(INVOICE, 'answer', { interaction_id: 'demo-ask', answers: [option(1)] });
    vi.advanceTimersByTime(STEP);
    await select(seen, 1);
    vi.advanceTimersByTime(STEP);
    seen.close();
    expect(seen.message.at(-1)?.text).toBe(data.pt.ask.options[1].final);
  });

  it('negar encerra sem rodar os testes', async () => {
    const seen = watch(INVOICE);
    await answerFirst();
    vi.advanceTimersByTime(STEP);
    await select(seen, 2);
    vi.advanceTimersByTime(STEP * 2);
    seen.close();
    expect(row(seen)?.state).toBe('idle');
    expect(seen.message.at(-1)?.text).toBe(data.pt.denied);
    expect(seen.message.some((event) => event.tool_name === 'Bash')).toBe(false);
  });

  it.each([
    ['texto livre', { kind: 'text', value: 'e se for por item?', type_index: 0, labels: [] }, ['user_msg', 'assistant_msg']],
    ['Conversar sobre isso', { kind: 'chat', chat_index: 0 }, ['assistant_msg']],
  ])('%s responde e mantém a pergunta, sem reabrir a folha', async (_name, given, kinds) => {
    const seen = watch(INVOICE);
    await post(INVOICE, 'answer', { interaction_id: 'demo-ask', answers: [given] });
    vi.advanceTimersByTime(STEP);
    expect(seen.message.map((event) => event.kind)).toEqual(kinds);
    expect(isDemoReply(seen.message.at(-1))).toBe(true);
    expect(seen.ask_question).toHaveLength(1);
    const state = seen.state.at(-1);
    expect(state).toMatchObject({ state: 'awaiting_input', question: data.pt.ask.question });
    expect(state?.interaction_id).not.toBe('demo-ask');

    // Os botões da conversa seguem o roteiro com a identidade nova.
    expect((await select(seen, 1)).status).toBe(200);
    expect(seen.state.at(-1)?.state).toBe('working');
    seen.close();
  });

  it('mensagem digitada em cada etapa responde e não perde a etapa', async () => {
    const seen = watch(INVOICE);
    const type = async () => {
      expect(await (await post(INVOICE, 'input', { text: 'oi' })).json()).toMatchObject({ ok: true });
    };
    const replies = () => seen.message.filter((event) => isDemoReply(event)).length;

    await type();
    vi.advanceTimersByTime(STEP);
    expect([replies(), row(seen)?.state, seen.state.at(-1)?.interaction_id]).toEqual([1, 'awaiting_input', 'demo-ask']);

    await answerFirst();
    await type();
    vi.advanceTimersByTime(STEP);
    expect([replies(), row(seen)?.question]).toEqual([2, data.pt.permission.question]);

    await type();
    vi.advanceTimersByTime(STEP);
    expect([replies(), row(seen)?.question]).toEqual([3, data.pt.permission.question]);

    await select(seen, 1);
    await type();
    vi.advanceTimersByTime(STEP);
    expect(replies()).toBe(4);
    expect(seen.message.at(-1)?.text).toBe(data.pt.ask.options[0].final);

    await type();
    expect(row(seen)?.state).toBe('working');
    vi.advanceTimersByTime(STEP);
    seen.close();
    expect([replies(), row(seen)?.state]).toEqual([5, 'idle']);
    expect(seen.message.at(-1)?.text).toBe(m.demo_example_body());
  });

  it('interromper cancela a espera e nenhuma mensagem chega depois', async () => {
    const seen = watch(INVOICE);
    await answerFirst();
    await post(INVOICE, 'interrupt');
    const count = seen.message.length;
    vi.advanceTimersByTime(STEP * 3);
    seen.close();
    expect(seen.message).toHaveLength(count);
    expect(seen.message.at(-1)).toMatchObject({ kind: 'notice', text: 'interrupted' });
    expect(row(seen)?.state).toBe('idle');
  });

  it('interromper na permissão vale como negar', async () => {
    const seen = watch(INVOICE);
    await answerFirst();
    vi.advanceTimersByTime(STEP);
    await post(INVOICE, 'interrupt');
    seen.close();
    expect(seen.message.at(-1)?.text).toBe(data.pt.denied);
    expect(row(seen)?.state).toBe('idle');
  });

  it('pergunta já respondida devolve 409', async () => {
    const seen = watch(INVOICE);
    await answerFirst();
    expect((await answerFirst()).status).toBe(409);
    vi.advanceTimersByTime(STEP);
    expect((await post(INVOICE, 'select', { option: 1, interaction_id: 'demo-ask' })).status).toBe(409);
    expect((await select(seen, 9)).status).toBe(409);
    seen.close();
    expect(row(seen)?.state).toBe('awaiting_input');
  });

  it('segue o idioma do primeiro uso', async () => {
    overwriteGetLocale(() => 'en');
    const seen = watch('invoice-total');
    overwriteGetLocale(() => 'pt');
    seen.close();
    expect(seen.ask_question[0]?.questions[0].question).toBe(data.en.ask.question);
    const list = await (await fetch(api(''))).json() as SessionInfo[];
    expect(list.map((session) => session.name)).toEqual(data.en.sessions.map((session) => session.name));
  });

  it('os dois idiomas têm o mesmo roteiro', () => {
    const shape = (value: unknown): unknown => Array.isArray(value) ? value.map(shape)
      : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, shape(item)])) : typeof value;
    expect(shape(data.en)).toEqual(shape(data.pt));
  });
});
