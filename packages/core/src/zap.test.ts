import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import * as m from './paraglide/messages';
import type { Server } from './servers';
import {
  WATCHED_CONTACTS_MAX, addWatched, addZapAllowed, disconnectZap, formatPhone, getZapChats, jidDigits, maskPhone, putAssistantWatched, putZapAllowed,
  removeWatched, removeZapAllowed, setWatchedMode, withWatched, zapAllowedBody, zapCodeMinutesLeft, zapFailedJob, zapGroupPeople, zapStepIndex, zapView,
  type WatchedContact, type ZapState,
} from './zap';

const server: Server = { id: 'a', label: 'a', baseUrl: 'https://a.test', token: 'token-a' };
const state = (extra: Partial<ZapState> = {}): ZapState => ({
  supported: true, unsupported_reason: null, installed: true, accepted_at: '2026-12-20T10:00:00Z', paused: false, assistant_elsewhere: false,
  installed_tag: 'v0.9.2', version: '0.9.2', account: 'agente', service: 'running', connected: true, number: '5521987654321',
  pairing: null, job: null, update: null, ...extra,
});
const owner = '5521991234567@s.whatsapp.net';
const urlOf = (input: unknown) => String(input instanceof Request ? input.url : input);
const ana = '5521900000001@s.whatsapp.net';

beforeEach(() => {
  _resetApiEnvForTests();
  _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

describe('zapView', () => {
  it.each<[string, Partial<ZapState>, ReturnType<typeof zapView>]>([
    ['sem pacote vence até a instalação', { supported: false, unsupported_reason: 'glibc_too_old' }, 'unsupported'],
    ['Assistente em outra máquina, mesmo conectado', { assistant_elsewhere: true }, 'elsewhere'],
    ['tarefa do dono andando', { job: { kind: 'install', step: 'download', done: false, error: null, outcome: null } }, 'working'],
    ['não instalado', { installed: false, account: null, service: 'absent', connected: false }, 'not_installed'],
    ['instalado sem conta', { account: null, connected: false }, 'no_account'],
    ['pausado, mesmo com a sessão do WhatsApp guardada', { paused: true, service: 'stopped' }, 'paused'],
    ['serviço que não responde', { service: 'stopped', connected: false }, 'unreachable'],
    ['aceita a conexão e não responde não é parear', { reachable: false, connected: false }, 'unreachable'],
    ['de pé sem sessão', { connected: false }, 'pairing'],
    ['conectado', {}, 'connected'],
    ['a atualização do relógio não troca a tela', { job: { kind: 'auto_update', step: 'download', done: false, error: null, outcome: null } }, 'connected'],
  ])('%s', (_name, extra, view) => {
    expect(zapView(state(extra))).toBe(view);
  });
});

it('a etapa da conta começa em "account"; etapa desconhecida é a primeira', () => {
  expect(zapStepIndex({ kind: 'account', step: 'service' })).toBe(1);
  expect(zapStepIndex({ kind: 'install', step: 'start' })).toBe(2);
  expect(zapStepIndex({ kind: 'install', step: 'account' })).toBe(0);
});

it('só a tarefa do dono que terminou com erro vira faixa de falha', () => {
  const error = { code: 'zap_account_refused', detail: 'dono inválido' };
  expect(zapFailedJob(state({ job: { kind: 'account', step: 'account', done: true, error, outcome: null } })))
    .toEqual({ kind: 'account', code: 'zap_account_refused', detail: 'dono inválido' });
  expect(zapFailedJob(state({ job: { kind: 'auto_update', step: 'download', done: true, error, outcome: null } }))).toBeNull();
  expect(zapFailedJob(state({ job: { kind: 'install', step: 'download', done: false, error, outcome: null } }))).toBeNull();
});

it('o código de pareamento vale em minutos arredondados para cima, sem negativo', () => {
  const now = Date.UTC(2026, 11, 20, 12, 0, 0);
  expect(zapCodeMinutesLeft({ valid_until: now / 1000 + 150 }, now)).toBe(3);
  expect(zapCodeMinutesLeft({ valid_until: now / 1000 - 10 }, now)).toBe(0);
});

it('número do Brasil com DDD e o meio escondido; fora do Brasil, + e os algarismos', () => {
  expect(formatPhone('5521987654321')).toBe('+55 21 98765-4321');
  expect(formatPhone('552187654321')).toBe('+55 21 8765-4321');
  expect(formatPhone('14155550123')).toBe('+14155550123');
  expect(maskPhone('5521987654321')).toBe('+55 21 9876••4321');
  expect(maskPhone('14155550123')).toBe('+141555••0123');
  expect(jidDigits('5521987654321:12@s.whatsapp.net')).toBe('5521987654321');
  expect(jidDigits('120363000000000001@g.us')).toBe('');
});

describe('contatos vigiados', () => {
  const mae: WatchedContact = { number: 'personal', jid: '5564999990001@s.whatsapp.net', name: 'Mãe', mode: 'draft' };
  const bruno: WatchedContact = { number: 'agent', jid: '5521900000002@s.whatsapp.net', name: 'Bruno', mode: 'reply' };

  it('acrescenta em "Só avisar" no número escolhido, sem repetir e até o teto', () => {
    expect(addWatched([mae, bruno], 'agent', { jid: ana, name: 'Ana' }))
      .toEqual([bruno, { number: 'agent', jid: ana, name: 'Ana', mode: 'notify' }]);
    expect(addWatched([mae, bruno], 'agent', { jid: bruno.jid, name: 'Bruno' })).toBeNull();
    const full = Array.from({ length: WATCHED_CONTACTS_MAX }, (_, i): WatchedContact =>
      ({ number: 'agent', jid: `55219000000${String(i).padStart(2, '0')}@s.whatsapp.net`, name: '', mode: 'notify' }));
    expect(addWatched([...full, mae], 'agent', { jid: ana, name: 'Ana' })).toBeNull();
    expect(addWatched([...full, mae], 'personal', { jid: ana, name: 'Ana' })).toHaveLength(2);
  });

  it('mudar o modo e tirar mexem só no número escolhido', () => {
    expect(setWatchedMode([mae, bruno], 'agent', bruno.jid, 'notify')).toEqual([{ ...bruno, mode: 'notify' }]);
    const mine = removeWatched([mae, bruno], 'agent', bruno.jid);
    expect(mine).toEqual([]);
    expect(withWatched([mae, bruno], 'agent', mine)).toEqual([mae]);
  });

  it('o PUT leva o número em cada contato, na rota dos vigiados', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({
      requests_week: 0, text_decisions_week: 0, calls_week: 0, watched_contacts: [bruno], ignored: [],
    })));
    await putAssistantWatched(server, 'agent', [{ ...bruno, number: 'personal' }]);
    const [url, init] = fetchMock.mock.calls[0];
    expect(urlOf(url)).toBe('https://a.test/api/assistant/whatsapp/watched');
    expect(init?.method).toBe('PUT');
    expect(JSON.parse(String(init?.body))).toEqual({ number: 'agent', contacts: [{ number: 'agent', jid: bruno.jid, name: 'Bruno', mode: 'reply' }] });
  });
});

describe('quem pode falar', () => {
  const read = { owner, allowed: [owner, ana], groups: ['1203@g.us'] };

  it('o dono não vai no allowed do PUT nem sai da lista', async () => {
    expect(zapAllowedBody({ ...read, allowed: [owner, ana, ana] })).toEqual({ owner, allowed: [ana], groups: ['1203@g.us'] });
    expect(removeZapAllowed(read, owner).allowed).toEqual([owner, ana]);
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify(read)));
    await putZapAllowed(server, read);
    const [url, init] = fetchMock.mock.calls[0];
    expect(urlOf(url)).toBe('https://a.test/api/zap/allowed');
    expect(JSON.parse(String(init?.body))).toEqual({ owner, allowed: [ana], groups: ['1203@g.us'] });
  });

  it('escolher contato busca no zap pela rota do número de agente, com a busca em q', async () => {
    const chats = [{ jid: ana, name: 'Ana', number: '5521900000001', group: false }];
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify({ chats })));
    await expect(getZapChats(server, ' jo ão ')).resolves.toEqual({ chats });
    await getZapChats(server);
    const [first, all] = fetchMock.mock.calls.map(([url]) => new URL(urlOf(url)));
    expect(first.pathname).toBe('/api/zap/chats');
    expect(first.searchParams.get('q')).toBe('jo ão');
    expect(all.pathname).toBe('/api/zap/chats');
    expect(all.searchParams.has('q')).toBe(false);
  });

  it('o grupo mostra quantas pessoas tem só quando o zap sabe', () => {
    expect(zapGroupPeople(12)).toBe(m.whatsapp_contact_people({ n: 12 }));
    expect(zapGroupPeople(12)).toContain('12');
    expect(zapGroupPeople(1)).toBe(m.whatsapp_contact_people_one());
    expect(zapGroupPeople(0)).toBeNull();
    expect(zapGroupPeople(undefined)).toBeNull();
  });

  it('grupo entra em groups; quem já fala não entra de novo', () => {
    expect(addZapAllowed(read, '9999@g.us')?.groups).toEqual(['1203@g.us', '9999@g.us']);
    expect(addZapAllowed(read, '5521900000003@s.whatsapp.net')?.allowed).toEqual([owner, ana, '5521900000003@s.whatsapp.net']);
    expect(addZapAllowed(read, owner)).toBeNull();
    expect(addZapAllowed(read, ana)).toBeNull();
    expect(removeZapAllowed(read, '1203@g.us').groups).toEqual([]);
  });
});

describe('desconectar', () => {
  it('saída não confirmada volta como sucesso com o aviso', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({ ok: true, confirmed: false, warning: 'confira no celular' })));
    await expect(disconnectZap(server)).resolves.toEqual({ ok: true, confirmed: false, warning: 'confira no celular' });
  });

  it('a recusa do zap é erro com o código e a frase dele', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({
      detail: { code: 'zap_disconnect_refused', params: {}, msg: 'sem sessão para sair' },
    }), { status: 409 }));
    await expect(disconnectZap(server)).rejects.toMatchObject({
      status: 409, code: 'zap_disconnect_refused', envelope: { msg: 'sem sessão para sair' },
    });
  });
});
