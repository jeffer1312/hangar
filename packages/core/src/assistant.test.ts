import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import {
  answerAssistantPending, approveAssistantCard, approveTimeout, assistantBetaMachine, assistantUploadUrlNative, cardLinkIds, discoverAssistant, featuredApps, getAssistantPendings, pickOwner,
  dismissAssistantCard, getClientApiForServer, hangarPreviewParts, assistantTakesOpened, postAssistantMessage, putAssistantBeta, readsApp, restoreAssistantCard, sendAssistantCard, splitCardLinks, startAssistantCard, uploadAssistantFile, type AssistantIntegration,
  type AssistantStatus,
} from './assistant';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import type { Server } from './servers';

const server = (id: string, extra: Partial<Server> = {}): Server => ({ id, label: id, baseUrl: `https://${id}.test`, token: `token-${id}`, ...extra });
const status = (enabled: boolean, machine: string, extra: Partial<AssistantStatus['settings']> = {}): AssistantStatus => ({
  machine, running: false, next_run_at: null, integrations: [],
  settings: { enabled, beta: true, configured: false, enabled_at: null, times: ['08:00'], weekdays: [1], model: 'sonnet', notes: [], ...extra },
});

beforeEach(() => {
  _resetApiEnvForTests();
  _limparEsfriamentoParaTestes();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('responder à sessão vai como mensagem da pessoa, com o aparelho de onde saiu', async () => {
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn(),
    deviceIdentity: () => ({ id: 'd1', kind: 'ios' }) });
  const fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{}', { status: 200 }));
  await answerAssistantPending(server('casa'), 'p1', 'Pode seguir', 'r-7');
  const init = fetchMock.mock.calls[0][1];
  const headers = new Headers(init?.headers);
  expect(headers.get('X-Hangar-Message-Source')).toBe('person');
  expect(headers.get('X-Hangar-Client')).toBe('ios');
  expect(headers.get('Authorization')).toBe('Bearer token-casa');
  expect(JSON.parse(String(init?.body))).toEqual({ text: 'Pode seguir', reply: 'r-7' });
});

it('acha a máquina ligada; a que falhou fica desconhecida, a antiga e a desligada não', async () => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    expect(url.pathname).toBe('/api/assistant');
    if (url.hostname === 'down.test') throw new TypeError('fetch failed');
    if (url.hostname === 'broken.test') return new Response('{}', { status: 500 });
    if (url.hostname === 'old.test') return new Response('{"detail":"Not Found"}', { status: 404 });
    return new Response(JSON.stringify(status(url.hostname === 'owner.test', url.hostname)), { status: 200 });
  });
  const result = await discoverAssistant([server('down'), server('broken'), server('old'), server('off'), server('owner'),
    server('guest', { invite: true })]);
  expect(result.owner?.server.id).toBe('owner');
  expect(result.owner?.status.machine).toBe('owner.test');
  expect(result.unknown.map((s) => s.id)).toEqual(['down', 'broken']);
});

it('nenhuma ligada e todas responderam: sem dona e sem desconhecidas', async () => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify(status(false, 'x')), { status: 200 }));
  const found = await discoverAssistant([server('a'), server('b')]);
  expect(found.owner).toBeNull();
  expect(found.unknown).toEqual([]);
});

it('dona: só ligada e no Beta; ligou sem data primeiro, depois a mais antiga, depois o nome', () => {
  const pick = (...list: AssistantStatus[]) => pickOwner(list.map((s) => ({ status: s })))?.status.machine ?? null;
  expect(pick(status(true, 'a', { beta: false }), status(false, 'b'))).toBeNull();
  expect(pick(status(true, 'a', { enabled_at: '2026-12-01T08:00:00Z' }), status(true, 'b'))).toBe('b');
  expect(pick(status(true, 'a', { enabled_at: '2026-12-02T08:00:00Z' }), status(true, 'b', { enabled_at: '2026-12-01T08:00:00Z' }))).toBe('b');
  expect(pick(status(true, 'b', { enabled_at: '2026-12-01T08:00:00Z' }), status(true, 'a', { enabled_at: '2026-12-01T08:00:00Z' }))).toBe('a');
  expect(pick(status(true, 'z'), status(true, 'a', { beta: false }))).toBe('z');
});

it('máquina do Beta: a dona, senão a ativa entre as que responderam; sem resposta nenhuma, a falha sobe', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const host = new URL(String(input instanceof Request ? input.url : input)).hostname;
    if (host === 'old.test') return new Response('{"detail":"Not Found"}', { status: 404 });
    if (host === 'down.test') throw new TypeError('fetch failed');
    return new Response(JSON.stringify(status(false, host, { beta: host === 'b.test' })), { status: 200 });
  });
  const found = await discoverAssistant([server('a'), server('b'), server('old'), server('down')]);
  expect(fetch).toHaveBeenCalledTimes(4);
  expect(assistantBetaMachine(found, 'b')?.status.settings.beta).toBe(true);
  expect(assistantBetaMachine(found, null)?.server.id).toBe('a');
  expect(assistantBetaMachine(found, 'old')).toBeNull();
  expect(assistantBetaMachine(found, 'down')?.server.id).toBe('a');
  const onlyDown = await discoverAssistant([server('down')]);
  expect(() => assistantBetaMachine(onlyDown, 'down')).toThrow();
});

it('máquina do Beta sem dona: a que tem o Assistente ligado fora do Beta vence a ativa', () => {
  const answer = (id: string, enabled: boolean, extra: Partial<AssistantStatus['settings']> = {}) => ({ server: server(id), status: status(enabled, id, extra) });
  const found = { owner: null, unknown: [], answers: [answer('a', false), answer('b', true, { beta: false }), answer('c', true, { beta: false, enabled_at: '2026-12-01T08:00:00Z' })] };
  expect(assistantBetaMachine(found, 'a')?.server.id).toBe('b');
  expect(assistantBetaMachine({ ...found, answers: [answer('a', false), answer('d', false)] }, 'a')?.server.id).toBe('a');
});

it('o interruptor do Beta grava só o campo beta em PUT /api/assistant/beta', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(JSON.stringify(status(true, 'a')), { status: 200 }));
  const answer = await putAssistantBeta(server('a'), true);
  const [url, init] = fetch.mock.calls[0];
  expect(new URL(String(url)).pathname).toBe('/api/assistant/beta');
  expect(init?.method).toBe('PUT');
  expect(JSON.parse(String(init?.body))).toEqual({ beta: true });
  expect(answer.settings.enabled).toBe(true);
});

it('resumo: cada link de cartão vira item, e a linha de baixo é o motivo dele', () => {
  const text = '**Bom dia, Ana!**\nDuas coisas hoje.\n- [Revisar o PR](assistant-card:k1)\n  O Ciclano pediu.\n- [Responder](assistant-card:k2)\nEle te marcou.\n\nFim.';
  expect(splitCardLinks(text)).toEqual([
    { kind: 'markdown', text: '**Bom dia, Ana!**\nDuas coisas hoje.' },
    { kind: 'card', id: 'k1', title: 'Revisar o PR', bullet: true },
    { kind: 'why', text: 'O Ciclano pediu.' },
    { kind: 'card', id: 'k2', title: 'Responder', bullet: true },
    { kind: 'why', text: 'Ele te marcou.' },
    { kind: 'markdown', text: 'Fim.' },
  ]);
  expect(cardLinkIds(text)).toEqual(['k1', 'k2']);
});

it('link no meio da frase mantém o texto antes dele', () => {
  expect(splitCardLinks('Ela confirmou a demo. [Mandar o link](assistant-card:k3)')).toEqual([
    { kind: 'markdown', text: 'Ela confirmou a demo.' },
    { kind: 'card', id: 'k3', title: 'Mandar o link', bullet: false },
  ]);
});

it('mensagem sem anexo manda só o texto; com anexo, a lista vai junto', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{}', { status: 200 }));
  await postAssistantMessage(server('a'), 'oi');
  await postAssistantMessage(server('a'), 'olha isso', ['1765-ab12cd.png']);
  const bodies = fetch.mock.calls.map(([, init]) => JSON.parse(String(init?.body)));
  expect(bodies).toEqual([{ text: 'oi' }, { text: 'olha isso', attachments: ['1765-ab12cd.png'] }]);
  expect(new URL(String(fetch.mock.calls[0][0])).pathname).toBe('/api/assistant/messages');
});

it('anexo sobe cru em POST /api/assistant/uploads com o nome no X-Filename', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{"file":"1765-ab12cd.png"}', { status: 200 }));
  const blob = new Blob(['png'], { type: 'image/png' });
  const answer = await uploadAssistantFile(server('a'), { name: 'print de tela.png', type: 'image/png', size: 3 }, blob);
  const [url, init] = fetch.mock.calls[0];
  expect(new URL(String(url)).pathname).toBe('/api/assistant/uploads');
  expect(init?.method).toBe('POST');
  const headers = new Headers(init?.headers);
  expect(headers.get('X-Filename')).toBe('print%20de%20tela.png');
  expect(headers.get('Content-Type')).toBe('image/png');
  expect(init?.body).toBe(blob);
  expect(answer.file).toBe('1765-ab12cd.png');
});

it('URL nativa do anexo: sem token, com a miniatura pedida', () => {
  expect(assistantUploadUrlNative(server('a'), 'x y.png')).toBe('https://a.test/api/assistant/uploads/x%20y.png');
  expect(assistantUploadUrlNative(server('a'), 'x.png', 160)).toBe('https://a.test/api/assistant/uploads/x.png?w=160');
});

const app = (id: string, logo: AssistantIntegration['logo'], status: AssistantIntegration['status'], readable = false): AssistantIntegration =>
  ({ id, name: id, logo, status, readable });

it('apps de destaque: Gmail, Agenda e Slack nessa ordem, um de cada, sem os outros', () => {
  const apps = [
    app('slack', 'slack', 'connected', true),
    app('gmail-pessoal', 'gmail', 'auth_required'),
    app('linear', null, 'connected', true),
    app('gmail-trabalho', 'gmail', 'connected', true),
    app('google-calendar', 'googlecalendar', 'not_connected'),
    app('gmail-velho', 'gmail', 'connected'),
  ];
  expect(featuredApps(apps).map((a) => a.id)).toEqual(['gmail-trabalho', 'google-calendar', 'slack']);
  expect(featuredApps([app('slack', 'slack', 'error')]).map((a) => a.id)).toEqual(['slack']);
});

it('a rodada lê só o app conectado com leitura', () => {
  expect(readsApp(app('a', 'gmail', 'connected', true))).toBe(true);
  expect(readsApp(app('b', 'gmail', 'connected', false))).toBe(false);
  expect(readsApp(app('c', 'gmail', 'auth_required', true))).toBe(false);
});

it('Iniciar com a sessão aberta grava o nome; sem ela, vai sem corpo', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{}', { status: 200 }));
  await startAssistantCard(server('a'), 'c1', 'revisar-pr');
  await startAssistantCard(server('a'), 'c2');
  expect(new URL(String(fetch.mock.calls[0][0])).pathname).toBe('/api/assistant/cards/c1/start');
  expect(JSON.parse(String(fetch.mock.calls[0][1]?.body))).toEqual({ session: 'revisar-pr' });
  expect(fetch.mock.calls[1][1]?.body).toBeUndefined();
});

it('descartar, desfazer e mandar: a rota de cada um; o descarte leva o id que o Desfazer cita, e o Mandar sempre o destino', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{}', { status: 200 }));
  await startAssistantCard(server('a'), 'c1', 'pmedico', { machine: 'notebook', account: '/h/.claude' });
  await dismissAssistantCard(server('a'), 'c1', 'never', 'd1');
  await restoreAssistantCard(server('a'), 'c1', 'd1');
  await sendAssistantCard(server('a'), 'c2', 'memoria');
  await sendAssistantCard(server('a'), 'c2', 'casa::memoria');
  const calls = fetch.mock.calls.map(([url, init]) => [new URL(String(url)).pathname, init?.body ? JSON.parse(String(init.body)) : undefined]);
  expect(calls).toEqual([
    ['/api/assistant/cards/c1/start', { session: 'pmedico', opened: { machine: 'notebook', account: '/h/.claude' } }],
    ['/api/assistant/cards/c1/dismiss', { reason: 'never', dismissal: 'd1' }],
    ['/api/assistant/cards/c1/restore', { dismissal: 'd1' }],
    ['/api/assistant/cards/c2/send', { session: 'memoria' }],
    ['/api/assistant/cards/c2/send', { session: 'casa::memoria' }],
  ]);
});

it('o Aprovar da resposta pelo WhatsApp espera mais que os 90 s do servidor; o das outras, o de sempre', async () => {
  const deadline = vi.spyOn(AbortSignal, 'timeout');
  vi.spyOn(globalThis, 'fetch').mockImplementation(async () => new Response('{}', { status: 200 }));
  await approveAssistantCard(server('a'), 'c1', undefined, approveTimeout('whatsapp_reply'));
  await approveAssistantCard(server('a'), 'c1', 'oi', approveTimeout('whatsapp'));
  await approveAssistantCard(server('a'), 'c1', undefined, approveTimeout('send_message'));
  const asked = deadline.mock.calls.map(([ms]) => ms);
  expect(asked.slice(0, 2).every((ms) => ms > 90_000)).toBe(true);
  expect(asked[2]).toBeLessThan(90_000);
});

it('a versão da API: a lida, 1 no servidor sem a rota, desconhecida sem resposta; só o anterior à 51 fica sem opened', async () => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const host = new URL(String(input)).hostname;
    if (host === 'down.test') throw new TypeError('fetch failed');
    if (host === 'old.test') return new Response('{"detail":"Not Found"}', { status: 404 });
    return new Response(JSON.stringify({ api: host === 'mid.test' ? 50 : 51 }), { status: 200 });
  });
  expect(await getClientApiForServer(server('new'))).toBe(51);
  expect(await getClientApiForServer(server('mid'))).toBe(50);
  expect(await getClientApiForServer(server('old'))).toBe(1);
  expect(await getClientApiForServer(server('down'))).toBeNull();
  expect([51, 50, 1, null].map(assistantTakesOpened)).toEqual([true, false, false, false]);
});

it('as pendências pedidas por id vêm em lotes de 200, juntas na ordem', async () => {
  const asked: string[][] = [];
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
    const ids = new URL(String(input), 'https://casa.test').searchParams.get('ids')!.split(',');
    asked.push(ids);
    return new Response(JSON.stringify({ pendings: ids.map((id) => ({ id })) }), { status: 200 });
  });
  const ids = Array.from({ length: 450 }, (_, i) => `p${i}`);
  const { pendings } = await getAssistantPendings(server('casa'), ids);
  expect(asked.map((a) => a.length)).toEqual([200, 200, 50]);
  expect(pendings.map((p) => p.id)).toEqual(ids);
});

it('a prévia do Hangar em frase vira título e citação; a crua segue como código', () => {
  expect(hangarPreviewParts('Recado para x:\n\nAcompanhe o CI.')).toEqual(['Recado para x', 'Acompanhe o CI.']);
  expect(hangarPreviewParts('Fechar a sessão x')).toEqual(['Fechar a sessão x', '']);
  expect(hangarPreviewParts('alvo: x\nmodo: rápido')).toBeNull();
  expect(hangarPreviewParts('Alvo: x\nTexto: oi')).toBeNull();
});
