// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { AppState, type AppStateStatus } from 'react-native';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, type AssistantAgenda, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { AGENDA_REREAD_MS, useAgenda, type AgendaRead } from './agenda';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' } as Server;
const today: AssistantAgenda = { state: 'ready', day: '2027-01-01', time_zone: 'UTC', events: [{ id: 'e1', title: 'Reunião', start: null, end: null, all_day: true }] };
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
const down = () => json({ detail: { code: 'assistant_agenda_unreadable', msg: 'login vencido' } }, 503);
let answer: () => Response | Promise<Response>;
let fetchMock: MockInstance<typeof globalThis.fetch>;
let back: (state: AppStateStatus) => void;
let read: AgendaRead;
let root: Root;
function Piece({ active }: { active: boolean }) { read = useAgenda(casa, active); return null; }
const show = (active = true) => act(async () => root.render(createElement(Piece, { active })));
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const asked = () => fetchMock.mock.calls.map(([url]) => String(url)).filter((url) => url.includes('/agenda')).map((url) => url.endsWith('?fresh=1'));
/** Espera a leitura de número `count` responder. */
const answered = (count: number, check: () => void) => act(async () => { await vi.waitFor(() => { expect(asked()).toHaveLength(count); check(); }); });

beforeEach(() => {
  vi.useFakeTimers({ now: new Date('2027-01-01T12:00:00Z') });
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  answer = () => json(today);
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url) => (String(url).includes('/agenda') ? answer() : new Response(null, { status: 204 })));
  vi.spyOn(AppState, 'addEventListener').mockImplementation((_type, listener) => { back = listener; return { remove: () => {} } as ReturnType<typeof AppState.addEventListener>; });
  root = createRoot(document.createElement('div'));
});
afterEach(async () => {
  await act(async () => root.unmount());
  Object.assign(AppState, { currentState: 'active' });
  vi.useRealTimers(); vi.restoreAllMocks(); _resetApiEnvForTests();
});

it('à vista ela se lê na hora, a cada cinco minutos e na volta ao app; escondida ou com o app atrás, não', async () => {
  await show(false);
  await pass(AGENDA_REREAD_MS);
  expect(asked()).toEqual([]);
  await show();
  await answered(1, () => expect(read.agenda).toEqual(today));
  await pass(AGENDA_REREAD_MS);
  expect(asked()).toHaveLength(2);
  Object.assign(AppState, { currentState: 'background' });
  await pass(AGENDA_REREAD_MS);
  expect(asked()).toHaveLength(2);
  Object.assign(AppState, { currentState: 'active' });
  await act(async () => back('active'));
  await show(false);
  await pass(AGENDA_REREAD_MS);
  expect(asked()).toEqual([false, false, false]);
});

it('a primeira leitura que falha diz o motivo, e o Tentar de novo lê sem o guardado', async () => {
  answer = down;
  await show();
  await answered(1, () => expect(read.error).toContain('login vencido'));
  expect(read.agenda).toBeNull();
  answer = () => json(today);
  await act(async () => read.load(true));
  expect(asked()).toEqual([false, true]);
  expect(read).toMatchObject({ agenda: today, error: '' });
});

it('a releitura que falha mantém os compromissos sem aviso, até o dia virar', async () => {
  await show();
  await answered(1, () => expect(read.agenda).toEqual(today));
  answer = down;
  await act(async () => read.load());
  expect(read).toMatchObject({ agenda: today, error: '' });
  vi.setSystemTime(new Date('2027-01-02T00:01:00Z'));
  await act(async () => { void read.load(); });
  await pass(0);
  expect(read.error).toContain('login vencido');
  expect(read.agenda).toBeNull();
});

it('com o dia virado, a agenda de ontem sai antes de a leitura nova responder', async () => {
  await show();
  await answered(1, () => expect(read.agenda).toEqual(today));
  let respond!: (r: Response) => void;
  answer = () => new Promise<Response>((resolve) => { respond = resolve; });
  vi.setSystemTime(new Date('2027-01-02T08:00:00Z'));
  await act(async () => { void read.load(); });
  expect(read).toMatchObject({ agenda: null, error: '' });
  const tomorrow = { ...today, day: '2027-01-02' };
  answer = () => json(tomorrow);
  respond(json(tomorrow));
  await pass(0);
  expect(read.agenda).toEqual(tomorrow);
});

it('a falha logo depois de conectar aparece, com o convite de conectar ainda na tela', async () => {
  answer = () => json({ ...today, state: 'missing', events: [] });
  await show();
  await answered(1, () => expect(read.agenda?.state).toBe('missing'));
  await act(async () => read.expectChange());
  await show(false);
  answer = down;
  await show();
  await answered(2, () => expect(read.error).toContain('login vencido'));
});

it('na volta de conectar, a leitura não aceita o guardado, e as seguintes sim', async () => {
  await show();
  await answered(1, () => expect(read.agenda).toEqual(today));
  await act(async () => read.expectChange());
  await show(false);
  answer = () => json({ ...today, events: [] });
  await show();
  await answered(2, () => expect(read.agenda?.events).toEqual([]));
  await act(async () => read.load());
  expect(asked()).toEqual([false, true, false]);
});
