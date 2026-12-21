import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes, type Server, type WhatsappOverview, type ZapState } from '@hangar/core';
import { disconnectZap, installZap, pairZapQr } from '@hangar/core';
import { chainZapReads, useZapStore } from './zapStore';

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

describe('releitura de fundo', () => {
  it('a próxima leitura só sai depois de a anterior terminar, e a cadeia segue sem o zap mudar', async () => {
    vi.useFakeTimers();
    try {
      const ends: Array<() => void> = [];
      const read = vi.fn(() => new Promise<void>((end) => { ends.push(end); }));
      const stop = chainZapReads(read, 1_000);
      await vi.advanceTimersByTimeAsync(1_000);
      expect(read).toHaveBeenCalledTimes(1);
      // A leitura mais lenta que o intervalo: nenhuma sai por cima dela.
      await vi.advanceTimersByTimeAsync(3_000);
      expect(read).toHaveBeenCalledTimes(1);
      // Termina sem trocar nada, como a que falhou: a seguinte sai um intervalo depois.
      ends[0]();
      await vi.advanceTimersByTimeAsync(999);
      expect(read).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(read).toHaveBeenCalledTimes(2);
      stop();
      ends[1]();
      await vi.advanceTimersByTimeAsync(5_000);
      expect(read).toHaveBeenCalledTimes(2);
    } finally { vi.useRealTimers(); }
  });

  it('a falha com o zap na tela não vira aviso; sem zap, vira', async () => {
    let fails = false;
    serve({ 'GET /api/zap': () => (fails ? refusal('zap_unreachable', 502) : json(zap({ connected: false, number: null }))) });
    useZapStore.getState().reset(server);
    await useZapStore.getState().pollZap(server);
    fails = true;
    await useZapStore.getState().pollZap(server);
    expect(useZapStore.getState()).toMatchObject({ zapError: '', zap: { connected: false } });

    useZapStore.getState().reset({ ...server, id: 'outro' });
    useZapStore.getState().reset(server);
    await useZapStore.getState().pollZap(server);
    expect(useZapStore.getState().zapError).not.toBe('');
  });

  it('o status calado com a ligação no ar não tira a faixa; sem ligação, o zap calado aparece', async () => {
    const call = { id: 'C1', contact: '5564999990000', name: 'Piterson', started_at: '2026-12-21T10:00:00Z', voice: 'gemini', mode: 'message' } as ZapState['call'];
    let state = zap({ call });
    serve({
      'GET /api/zap': () => json(state),
      'GET /api/zap/allowed': () => json({ owner: '5521991234567@s.whatsapp.net', allowed: [], groups: [] }),
      'GET /api/zap/chats': () => json({ chats: [] }),
    });
    const store = () => useZapStore.getState();
    store().reset(server);
    await store().pollZap(server);
    state = zap({ reachable: false, call });
    await store().pollZap(server);
    expect(store().zap?.reachable).not.toBe(false);
    expect(store().zap?.call?.name).toBe('Piterson');

    state = zap({ reachable: false, call: null });
    await store().pollZap(server);
    expect(store().zap?.reachable).toBe(false);
  });

  it('releituras que falham em seguida tiram a faixa da ligação e mostram a falha; a volta do servidor tira o aviso', async () => {
    const call = { id: 'C1', contact: '5564999990000', name: 'Piterson', started_at: '2026-12-21T10:00:00Z', voice: 'gemini', mode: 'message' } as ZapState['call'];
    let down = false;
    serve({
      'GET /api/zap': () => (down ? refusal('zap_unreachable', 502) : json(zap({ call }))),
      'GET /api/zap/allowed': () => json({ owner: '5521991234567@s.whatsapp.net', allowed: [], groups: [] }),
      'GET /api/zap/chats': () => json({ chats: [] }),
    });
    const store = () => useZapStore.getState();
    store().reset(server);
    await store().pollZap(server);
    down = true;
    await store().pollZap(server);
    await store().pollZap(server);
    expect(store()).toMatchObject({ zapError: '', zap: { call: { name: 'Piterson' } } });
    await store().pollZap(server);
    expect(store().zap?.call).toBeNull();
    expect(store().zapError).not.toBe('');

    down = false;
    await store().pollZap(server);
    expect(store()).toMatchObject({ zapError: '', zap: { call: { name: 'Piterson' } } });
  });

  it('na passagem do pareamento para conectado traz a lista uma vez, sem insistir na que falhou', async () => {
    let state = zap({ connected: false, number: null });
    let allowedFails = false;
    let allowedReads = 0;
    serve({
      'GET /api/zap': () => json(state),
      'GET /api/zap/allowed': () => {
        allowedReads += 1;
        return allowedFails ? refusal('zap_unreachable', 502) : json({ owner: '5521991234567@s.whatsapp.net', allowed: [], groups: [] });
      },
      'GET /api/zap/chats': () => json({ chats: [] }),
    });
    const store = () => useZapStore.getState();
    store().reset(server);
    await store().pollZap(server);
    state = zap();
    await store().pollZap(server);
    await vi.waitFor(() => expect(store().allowed).not.toBeNull(), { timeout: 5_000 });
    expect(allowedReads).toBe(1);

    // A lista que falhou na passagem: nem a leitura seguinte nem outra passagem a repetem; a da pessoa repete.
    store().reset({ ...server, id: 'outro' });
    store().reset(server);
    state = zap({ connected: false, number: null });
    allowedFails = true;
    allowedReads = 0;
    await store().pollZap(server);
    state = zap();
    await store().pollZap(server);
    await vi.waitFor(() => expect(store().allowedError).not.toBe(''), { timeout: 5_000 });
    await store().pollZap(server);
    state = zap({ connected: false, number: null });
    await store().pollZap(server);
    state = zap();
    await store().pollZap(server);
    expect(allowedReads).toBe(1);
    await store().loadZap(server);
    await vi.waitFor(() => expect(allowedReads).toBe(2), { timeout: 5_000 });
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
