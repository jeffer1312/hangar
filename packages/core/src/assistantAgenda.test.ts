import { afterEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { agendaLeft, agendaWhen, getAssistantAgenda, isAgendaToday, type AssistantAgendaEvent } from './assistantAgenda';
import { errorText } from './errosApi';
import { _limparEsfriamentoParaTestes, retryAfterMs } from './esfriamento';
import * as m from './paraglide/messages';
import type { Server } from './servers';

const casa: Server = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' };
const event = (id: string, over: Partial<AssistantAgendaEvent> = {}): AssistantAgendaEvent =>
  ({ id, title: id, start: '2027-01-01T10:00:00-03:00', end: '2027-01-01T11:00:00-03:00', all_day: false, ...over });
const at = (iso: string) => Date.parse(iso);

const connect = () => configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });

afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); });

it('o compromisso sai quando termina; o de dia todo e o sem término ficam', () => {
  const events = [event('dia', { all_day: true, start: null, end: null }), event('reuniao'), event('sem-fim', { end: null })];
  const left = (now: string) => agendaLeft(events, at(now)).map((e) => e.id);
  expect(left('2027-01-01T13:59:59Z')).toEqual(['dia', 'reuniao', 'sem-fim']);
  expect(left('2027-01-01T14:00:00Z')).toEqual(['dia', 'sem-fim']);
});

it('o dia vira no fuso da máquina, e não no do aparelho', () => {
  const agenda = { day: '2027-01-01', time_zone: 'America/Sao_Paulo' };
  expect(isAgendaToday(agenda, at('2027-01-02T02:59:00Z'))).toBe(true);
  expect(isAgendaToday(agenda, at('2027-01-02T03:00:00Z'))).toBe(false);
  expect(isAgendaToday({ ...agenda, time_zone: 'Lua/Base' }, at('2027-01-05T00:00:00Z'))).toBe(true);
});

// No relógio do aparelho, qualquer que seja o fuso do teste; o mês é janeiro de 2027, e o dia 0 é 31/12.
const local = (day: number, hour: number) => new Date(2027, 0, day, hour).toISOString();
it.each([
  ['de hoje', local(1, 10), local(1, 11), { from: local(1, 10) }],
  ['de hoje até amanhã', local(1, 22), local(2, 2), { from: local(1, 22) }],
  ['de hoje sem término', local(1, 10), null, { from: local(1, 10) }],
  ['de ontem que termina hoje', local(0, 22), local(1, 13), { until: local(1, 13) }],
  ['de outros dias que passa por hoje', local(-1, 9), local(3, 18), 'all_day'],
  ['de ontem até o fim de hoje', local(0, 9), local(2, 0), 'all_day'],
  ['de meia-noite a meia-noite', local(1, 0), local(2, 0), 'all_day'],
  ['de dia todo', null, null, 'all_day'],
])('o compromisso %s diz quando é pelo dia do aparelho', (_, start, end, when) => {
  expect(agendaWhen({ start, end }, at(local(1, 12)))).toEqual(when);
});

it('a leitura que demora tem 30 s, e o prazo vencido não conta como máquina fora do ar', async () => {
  connect();
  const limit = new AbortController();
  const timeout = vi.spyOn(AbortSignal, 'timeout').mockReturnValue(limit.signal);
  vi.spyOn(globalThis, 'fetch').mockImplementation((_url, init) => new Promise<Response>((_resolve, reject) => {
    init?.signal?.addEventListener('abort', () => reject(init.signal!.reason), { once: true });
    if (init?.signal?.aborted) reject(init.signal.reason);
  }));
  const reading = getAssistantAgenda(casa);
  const failed = expect(reading).rejects.toThrow('30s');
  expect(timeout).toHaveBeenCalledWith(30_000);
  limit.abort(new DOMException('prazo esgotado', 'TimeoutError'));
  await failed;
  expect(retryAfterMs('casa')).toBe(0);
});

it('só a leitura nova ignora o guardado, e a falha diz o motivo', async () => {
  connect();
  const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async () =>
    new Response(JSON.stringify({ detail: { code: 'assistant_agenda_unreadable', msg: 'login vencido' } }), { status: 503 }));
  const error = await getAssistantAgenda(casa).catch((e: unknown) => e);
  await getAssistantAgenda(casa, true).catch(() => {});
  expect(fetchMock.mock.calls.map(([url]) => String(url))).toEqual(['https://casa.test/api/assistant/agenda', 'https://casa.test/api/assistant/agenda?fresh=1']);
  expect(errorText(error)).toContain(m.assistant_agenda_err_unreadable());
  expect(errorText(error)).toContain('login vencido');
});
