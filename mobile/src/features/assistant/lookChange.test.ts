import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, definirSemPrazo, _limparEsfriamentoParaTestes, type AssistantMessage, type Server } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';
import { useAssistantLook } from './look';
import { messageUndos, undoLook, useLookUndos } from './lookChange';

const casa = { id: 'casa', label: 'Casa', baseUrl: 'https://casa.test', token: 'owner' } as Server;
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status });
const view = (undo: string | null) => json({ rev: 'r', error: null, characters: [], images: [], undo, look: { version: 1, character: 'orb', accent: '#7c87e8', pieces: [] } });
const refusal = (status: number, code: string) => () => json({ detail: { code, msg: 'x' } }, status);
const offline = (): Response => { throw new TypeError('sem rede'); };
const said = (id: string, look_undo?: string) => ({ id, look_undo }) as AssistantMessage;
const state = () => useLookUndos.getState()['casa:u7'];
const current = () => useAssistantLook.getState().byServer.casa?.view?.undo;
let undo: () => Response;
let read: () => Response;
let sent: unknown[];

beforeEach(() => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes();
  // A falha de rede de um pedido não segura o seguinte.
  definirSemPrazo(() => true);
  configureApi({ getBaseUrl: () => casa.baseUrl, getToken: () => casa.token, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  sent = [];
  read = () => view('u7');
  useLookUndos.setState({}, true);
  useAssistantLook.setState({ owner: null, byServer: {} });
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (_url, init) => {
    if (init?.method !== 'POST') return read();
    sent.push(JSON.parse(String(init.body)));
    return undo();
  });
});
afterEach(() => { vi.restoreAllMocks(); definirSemPrazo(() => false); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); });

it('o Desfazer fica só na última mensagem da aparência de agora, e nas que já tiveram um pedido', () => {
  const messages = [said('m1', 'u1'), said('m2', 'u2'), said('m3', 'u3'), said('m4', 'u3'), said('m5'), said('m6', 'u4')];
  const at = (now: string | null, asked: Parameters<typeof messageUndos>[3] = {}) => [...messageUndos('casa', messages, now, asked)];
  expect(at('u3')).toEqual([['m4', 'u3']]);
  expect(at(null)).toEqual([]);
  expect(at('u3', { 'casa:u1': 'done', 'casa:u2': 'refused', 'casa:u4': { error: 'x', lost: false }, 'outra:u4': 'done' })).toEqual([['m4', 'u3'], ['m2', 'u2'], ['m1', 'u1']]);
});

it('feito, não é pedido de novo', async () => {
  undo = () => view(null);
  undoLook(casa, 'u7');
  expect(state()).toBe('busy');
  await vi.waitFor(() => expect(state()).toBe('done'));
  undoLook(casa, 'u7');
  expect(sent).toEqual([{ id: 'u7' }]);
});

it.each([[409, 'look_changed'], [404, 'look_undo_missing']])('recusado com %i %s, relê a aparência', async (status, code) => {
  undo = refusal(status, code);
  read = () => view('u8');
  undoLook(casa, 'u7');
  await vi.waitFor(() => expect(state()).toBe('refused'));
  await vi.waitFor(() => expect(current()).toBe('u8'));
});

it('sem resposta, relê a aparência; pedido de novo, a recusa do que já tinha desfeito conta como feito', async () => {
  undo = offline;
  read = () => view(null);
  undoLook(casa, 'u7');
  await vi.waitFor(() => expect(state()).toMatchObject({ lost: true }));
  await vi.waitFor(() => expect(current()).toBeNull());
  // A mensagem continua com o aviso, que passa a dizer "Desfeito".
  expect([...messageUndos('casa', [said('m1', 'u7')], null, useLookUndos.getState())]).toEqual([['m1', 'u7']]);
  undo = refusal(404, 'look_undo_missing');
  undoLook(casa, 'u7');
  await vi.waitFor(() => expect(state()).toBe('done'));
});
