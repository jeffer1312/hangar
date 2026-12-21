import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes, type Server, type WhatsappOverview, type ZapState } from '@hangar/core';
import { disconnectZap, installZap, pairZapQr } from '@hangar/core';
import { useZapStore } from './zapStore';

const server: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const zap = (extra: Partial<ZapState> = {}): ZapState => ({
  supported: true, unsupported_reason: null, installed: true, accepted_at: '2026-12-20T10:00:00Z', paused: false, assistant_elsewhere: false,
  installed_tag: 'v0.9.2', version: '0.9.2', account: 'agente', service: 'running', connected: true, number: '5521987654321',
  pairing: null, job: null, update: null, ...extra,
});
const overview = (extra: Partial<WhatsappOverview> = {}): WhatsappOverview => ({
  requests_week: 31, text_decisions_week: 9, calls_week: 2, watched_contacts: [], ignored: [], ...extra,
});
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
const refusal = (code: string, status: number) => json({ detail: { code, params: {}, msg: code } }, status);

/** O servidor do Hangar de mentira: cada rota responde o que o teste pôs em `routes`. */
function serve(routes: Record<string, () => Response>) {
  return vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    const key = `${init?.method ?? 'GET'} ${url.pathname}`;
    const route = routes[key];
    if (!route) throw new Error(`rota sem resposta no teste: ${key}`);
    return route();
  });
}

beforeEach(() => {
  _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  useZapStore.getState().reset({ ...server, id: 'outro' });
});
afterEach(() => { vi.restoreAllMocks(); _limparEsfriamentoParaTestes(); });

describe('número de agente', () => {
  it('desconectar sem a confirmação do WhatsApp deixa o aviso até a conta voltar a conectar', async () => {
    let state = zap();
    serve({
      'GET /api/zap': () => json(state),
      'POST /api/zap/disconnect': () => { state = zap({ connected: false, number: null }); return json({ ok: true, confirmed: false, warning: 'confira' }); },
      'POST /api/zap/pair': () => json({}),
    });
    const store = useZapStore.getState();
    store.reset(server);
    await store.act(server, 'disconnect', disconnectZap);
    expect(useZapStore.getState().unconfirmed).toBe(true);
    expect(useZapStore.getState().actionError).toBe('');
    // O QR que a tela pede logo depois não apaga o aviso.
    await useZapStore.getState().act(server, 'pair', pairZapQr);
    expect(useZapStore.getState().unconfirmed).toBe(true);

    state = zap();
    await useZapStore.getState().loadZap(server);
    expect(useZapStore.getState().unconfirmed).toBe(false);
  });

  it('servidor sem as rotas do zap esconde o seletor; falha do servidor aparece', async () => {
    serve({ 'GET /api/zap': () => new Response('{"detail":"Not Found"}', { status: 404 }) });
    useZapStore.getState().reset(server);
    await useZapStore.getState().loadZap(server);
    expect(useZapStore.getState()).toMatchObject({ zapMissing: true, zapError: '' });

    vi.restoreAllMocks();
    serve({ 'GET /api/zap': () => refusal('zap_unreachable', 502) });
    await useZapStore.getState().loadZap(server);
    expect(useZapStore.getState().zapMissing).toBe(false);
    expect(useZapStore.getState().zapError).not.toBe('');
  });

  it('instalar com outra tarefa em curso acompanha a tarefa, sem erro na tela', async () => {
    serve({
      'GET /api/zap': () => json(zap({ installed: false, account: null, job: { kind: 'install', step: 'download', done: false, error: null, outcome: null } })),
      'POST /api/zap/install': () => refusal('zap_busy', 409),
    });
    useZapStore.getState().reset(server);
    await useZapStore.getState().act(server, 'install', installZap);
    await vi.waitFor(() => expect(useZapStore.getState().zap?.job?.kind).toBe('install'), { timeout: 5_000 });
    expect(useZapStore.getState().actionError).toBe('');
    expect(useZapStore.getState().busy).toBeNull();
  });
});

describe('quem pode falar', () => {
  it('os chips ganham o nome que o zap dá ao contato e ao grupo', async () => {
    const ana = '5521900000001@s.whatsapp.net';
    const grupo = '120363000000000012@g.us';
    serve({
      'GET /api/zap': () => json(zap()),
      'GET /api/zap/allowed': () => json({ owner: '5521991234567@s.whatsapp.net', allowed: [ana], groups: [grupo] }),
      'GET /api/assistant/whatsapp': () => json(overview()),
      'GET /api/assistant': () => json({ settings: { enabled: true, configured: true, enabled_at: null, times: [], weekdays: [], model: '', notes: [], instructions: '' },
        machine: 'casa', running: false, next_run_at: null, integrations: [] }),
      'GET /api/zap/chats': () => json({ chats: [
        { jid: ana, name: 'Ana Souza', number: '5521900000001', group: false },
        { jid: grupo, name: 'Família', number: '', group: true },
      ] }),
    });
    await useZapStore.getState().load(server);
    await vi.waitFor(() => expect(useZapStore.getState().names).toEqual({ [ana]: 'Ana Souza', [grupo]: 'Família' }), { timeout: 5_000 });
  });
});

describe('contatos vigiados', () => {
  it('a gravação recusada volta a lista de antes e mostra a falha', async () => {
    const before = overview({ watched_contacts: [{ number: 'personal', jid: '5564999990001@s.whatsapp.net', name: 'Mãe', mode: 'notify' }] });
    serve({
      'GET /api/zap': () => json(zap()),
      'GET /api/zap/allowed': () => json({ owner: '5521991234567@s.whatsapp.net', allowed: [], groups: [] }),
      'GET /api/assistant/whatsapp': () => json(before),
      'GET /api/assistant': () => json({ settings: { enabled: true, configured: true, enabled_at: null, times: [], weekdays: [], model: '', notes: [], instructions: '' },
        machine: 'casa', running: false, next_run_at: null, integrations: [] }),
      'PUT /api/assistant/whatsapp/watched': () => refusal('assistant_invalid', 400),
      'GET /api/zap/chats': () => json({ chats: [] }),
    });
    await useZapStore.getState().load(server);
    await useZapStore.getState().saveWatched(server, 'personal', [
      { number: 'personal', jid: '5564999990001@s.whatsapp.net', name: 'Mãe', mode: 'draft' },
    ]);
    expect(useZapStore.getState().overview).toEqual(before);
    expect(useZapStore.getState().saveError).not.toBe('');
  });
});
