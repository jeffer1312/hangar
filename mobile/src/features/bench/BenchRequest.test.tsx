// @vitest-environment happy-dom
import { act, createElement, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterAll, afterEach, beforeEach, expect, it, vi } from 'vitest';
import { BENCH_REQUEST_MAX_FILES, benchEffortName, benchElapsed, benchReady, configureApi, _limparEsfriamentoParaTestes, type BenchEvent, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { _reloadPendingForTests } from '../../stores/pendingDictations';
import { useServers } from '../../stores/servers';
import { keptServerSwitched, resetKept } from '../config/keptState';
import { clearBenchFeed, setBenchFeed } from './benchFeed';
import { BenchRoute } from './BenchScreen';
// As telas do pedido entram por `lazy`: carregadas aqui, o teste não espera o módulo.
import './RequestHome';
import './RequestView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const nav = vi.hoisted(() => ({ params: {} as Record<string, string>, focus: 0, push: vi.fn(), replace: vi.fn() }));
const web = vi.hoisted(() => ({ props: [] as Record<string, unknown>[] }));
const live = vi.hoisted(() => ({ byServerRecord: {} as Record<string, object[]>, retain: () => () => {} }));
const phone = vi.hoisted(() => new Map<string, string>());
const clipboard = vi.hoisted(() => ({ setStringAsync: vi.fn(async (_text: string) => true) }));
vi.mock('expo-router', () => ({
  useLocalSearchParams: () => nav.params, useRouter: () => nav, useIsFocused: () => true, router: nav,
  useFocusEffect: (effect: () => void) => useEffect(effect, [effect, nav.focus]),
  Stack: { Screen: () => null },
}));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-secure-store', () => ({ setItemAsync: vi.fn().mockResolvedValue(undefined), getItemAsync: vi.fn().mockResolvedValue(null) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../stores/sessions', () => ({ useSessions: Object.assign((pick: (s: typeof live) => unknown) => pick(live), { getState: () => live }) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children, open }: { children: ReactNode; open?: boolean }) => (open ? createElement('section', null, children) : null) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn(), aviso: vi.fn() } }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({ paragraph: {} }) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));
vi.mock('react-native-webview', () => ({ WebView: (props: { source: { html: string } }) => { web.props.push(props); return createElement('div', { 'data-html': props.source.html }); } }));
// Módulos nativos que o compositor puxa; aqui não importam.
vi.mock('@react-native-menu/menu', () => ({ MenuView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-blur', async () => { const { View } = await import('react-native'); return { BlurTargetView: View, BlurView: View }; });
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));
vi.mock('react-native-keyboard-controller', async () => { const { ScrollView, View } = await import('react-native'); return { KeyboardAvoidingView: View, KeyboardAwareScrollView: ScrollView }; });
vi.mock('expo-clipboard', () => clipboard);
vi.mock('expo-audio', async () => ({ ...(await import('../../tests/nativeFakes')).audioModule, createAudioPlayer: vi.fn() }));
vi.mock('expo-image-picker', () => ({}));
vi.mock('expo-document-picker', () => ({}));
// O aceite do envio à IA já dado neste aparelho.
vi.mock('../../stores/prefs', () => ({ prefs: { getBoolean: (key: string) => (key === 'ai.consent.v1' ? true : undefined), getString: (key: string) => phone.get(key),
  set: (key: string, value: string) => { phone.set(key, value); }, remove: (key: string) => { phone.delete(key); }, getAllKeys: () => [...phone.keys()] } }));
vi.mock('../ditado/ditadoEstiloStore', () => ({ dictationStyleStore: () => ({ getState: () => ({ pronto: false }) }) }));
vi.mock('../ditado/EstiloPill', () => ({ DictationStyleMenu: () => null, useDictationStyleLabel: () => 'estilo' }));
// O microfone do aparelho: tocar grava, tocar de novo entrega o áudio.
vi.mock('../ditado/useDitado', async () => {
  const { useState } = await import('react');
  return { useDitado: ({ onFim }: { onFim: (file: File, motivo: string, uri: string, stop: { stoppedAt: number; fileAt: number }) => void }) => {
    const [gravando, setGravando] = useState(false);
    return { gravando, rms: { value: 0 }, iniciar: async () => setGravando(true), parar: async () => {
      setGravando(false);
      onFim(new File(['audio'], 'fala.m4a', { type: 'audio/mp4' }), 'botao', 'file:///fala.m4a', { stoppedAt: 0, fileAt: 0 });
    } };
  } };
});
// A folha do + com os seletores do aparelho; escolher devolve um anexo fixo.
vi.mock('../../ui/AttachSheet', () => ({ AttachSheet: ({ open, onPick, onClose }: { open: boolean; onPick: (a: unknown) => void; onClose: () => void }) => (open
  ? createElement('button', { 'aria-label': 'pick-image', onClick: () => { onPick({ uri: 'file:///foto.png', name: 'foto.png', mime: 'image/png', kind: 'image', size: 10 }); onClose(); } }) : null) }));
vi.mock('../../chat/draftAttachments', () => ({
  retainDraftAttachment: async (a: { uri: string }) => ({ ...a, uri: a.uri.replace('file:///', 'file:///copias/') }), removeDraftAttachment: () => {},
}));
// O envio nativo lê o arquivo do disco; aqui vai pelo mesmo fetch falso, com o caminho no corpo.
vi.mock('../../net/uploadFromDisk', () => ({
  sendFromDisk: (uri: string) => (url: string, init?: RequestInit) => globalThis.fetch(url, { ...init, body: uri }), diskFileSize: async () => 4096,
}));

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const NOW = 1_800_000_000;
const REQUEST = '/api/bench/requests/r9';
const OVERVIEW = '/api/bench/overview';
const UPLOADS = '/api/assistant/uploads';
type Draft = { revision: number; ask_request_id?: string; new_run: object | null; new_request: Record<string, unknown> | null };
type Body = Record<string, unknown> | null;

// O servidor de mentira: guarda o rascunho e a escolha.
let draft: Draft;
let overview: Record<string, unknown>;
let request: Record<string, unknown>;
let sent: { method: string; path: string; body: Body }[];
let override: Record<string, () => Response | Promise<Response>>;
let container: HTMLDivElement;
let root: Root;
const json = (data: unknown, status = 200) => () => new Response(JSON.stringify(data), { status });
const refusal = (code: string, status: number, params: object = {}, msg = 'x') => json({ detail: { code, msg, params } }, status);
const NAMES = ['Alfa', 'Beta', 'Gama', 'Delta', 'Eco', 'Fox', 'Golfe'];
const competitors = NAMES.map((name, i) => ({ id: `c${i + 1}`, name, harness: 'codex', model: `m${i + 1}`, effort: null, account: null, engine: null }));
const who = (i: number) => ({ id: `c${i + 1}`, name: NAMES[i], harness: 'codex', engine: null, model: `m${i + 1}`, effort: null });
const answer = (id: string, extra: object = {}) => ({ id, state: 'done', step: null, since_ts: null, agent_s: null, kind: 'text', text: `texto ${id}`, reason: null, competitor: null,
  usd: null, usd_partial: false, ...extra });
const asked = (extra: object = {}) => ({ run_id: 'r9', phase: 'done', stage: 'choosing', revision: 1, again: false, prompt: 'Escreva um aviso.', project: null, files: [], pick: null,
  answers: [answer('p1'), answer('p2', { kind: 'page', text: null }), answer('p3', { state: 'failed', kind: null, text: null })], ...extra });
const reveal = (pick: object, revision: number) => ({ ...request, stage: 'revealed', revision, pick,
  answers: (request.answers as object[]).map((a, i) => ({ ...a, competitor: who(i), agent_s: 240, reason: (a as { state: string }).state === 'failed' ? 'answer_missing' : null })) });
const run = (extra: object = {}) => ({ run_id: 'r9', kind: 'request', created_ts: NOW - 60, suite_name: 'r9', suite_path: '/runs/r9', state: 'running', total: 3, done: 1, failed: 0,
  running: [], cost_usd: 0, estimate_usd: null, competitors: [{ id: 'c1', name: 'Alfa' }, { id: 'c2', name: 'Beta' }, { id: 'c3', name: 'Gama' }], cases: ['duel-own'], env: 'clean',
  error: null, paused: [], dropped: [], ...extra });
const listed = (extra: object = {}) => ({ run_id: 'r9', created_ts: NOW - 60, phase: 'done', stage: 'choosing', title: 'Escreva um aviso.', agents: 3, answers_done: 3, picked: null, ...extra });

function respond(method: string, path: string, body: Body): Response | Promise<Response> {
  const own = override[`${method} ${path}`];
  if (own) return own();
  if (path === OVERVIEW) return json(overview)();
  if (path === '/api/bench/competitors') return json({ competitors })();
  if (path === '/api/bench/draft') {
    if (method === 'PUT') {
      if (body!.expected_revision !== draft.revision) return refusal('bench_draft_conflict', 409, { draft })();
      draft = { ...draft, revision: draft.revision + 1, new_request: body!.new_request as Draft['new_request'] };
    }
    return json(draft)();
  }
  if (path === UPLOADS) return json({ file: 'u1.png' })();
  if (path === '/api/bench/requests') return json({ run_id: 'r9' }, 202)();
  const page = path.startsWith('/api/bench/duels/r9/pages/') ? path.split('/').pop() : '';
  if (page) return new Response(`<html><head></head><body>página ${page}</body></html>`);
  if (path === `${REQUEST}/pick`) request = reveal({ choice: body!.choice, answer: body!.answer ?? null }, (request.revision as number) + 1);
  if (path === `${REQUEST}/restart`) request = asked({ revision: (request.revision as number) + 1, again: true });
  return path.startsWith(REQUEST) ? json(request)() : new Response('{}', { status: 404 });
}

const text = () => container.textContent ?? '';
const render = () => act(async () => root.render(createElement(BenchRoute)));
const until = (check: () => void) => vi.waitFor(async () => { await act(async () => {}); check(); }, { timeout: 5000 });
const button = (label: string) => [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === label);
const press = async (label: string) => {
  await until(() => expect(button(label)?.disabled, label).toBe(false));
  await act(async () => button(label)!.click());
};
const field = () => container.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${m.native_bench_request_placeholder()}"]`);
const write = async (value: string) => {
  await until(() => expect(field()).toBeTruthy());
  await act(async () => { field()!.value = value; field()!.dispatchEvent(new Event('input', { bubbles: true })); });
};
const calls = (method: string, path: string) => sent.filter((x) => x.method === method && x.path === path);
const pages = () => [...container.querySelectorAll('[data-html]')].map((x) => /página (\w+)/.exec(x.getAttribute('data-html') ?? '')?.[1]);
const letter = (name: string) => m.native_bench_request_letter({ letter: name });
const feed = (extra: Partial<BenchEvent> = {}) => act(async () => setBenchFeed('casa', { active: null, finished: null, available: true, ...extra }));
const openAsk = async () => { nav.params = { view: 'requests' }; await render(); };
const openRequest = async () => { nav.params = { view: 'request', run: 'r9' }; await render(); };

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW * 1000);
  container = document.createElement('div'); root = createRoot(container);
  nav.params = {}; nav.focus = 0; web.props = []; nav.push.mockClear(); nav.replace.mockClear(); clipboard.setStringAsync.mockClear();
  draft = { revision: 1, ask_request_id: 'req-1', new_run: null, new_request: null };
  overview = { active: null, runs: [], suites: [], duels: [], requests: [] };
  request = asked();
  sent = []; override = {};
  resetKept();
  phone.clear();
  _reloadPendingForTests();
  _limparEsfriamentoParaTestes();
  clearBenchFeed();
  useServers.setState({ ready: true, activeId: 'casa', servers: [server] });
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const { pathname: path } = new URL(String(url));
    const method = init?.method ?? 'GET';
    const body = typeof init?.body === 'string' && init.body.startsWith('{') ? JSON.parse(init.body) as Body : null;
    sent.push({ method, path, body });
    return respond(method, path, body);
  }));
});
// A rede falsa fica até o fim: sair da tela grava o rascunho, e essa gravação não pode achar a de verdade.
afterEach(async () => { await act(async () => root.unmount()); clearBenchFeed(); vi.useRealTimers(); });
afterAll(() => vi.unstubAllGlobals());

it('o pedido vai para quatro agentes com o id do rascunho, e a tela dele abre', async () => {
  await openAsk();
  await until(() => expect(text()).toContain(m.native_bench_request_goes_to({ count: '4' })));
  expect(button(m.native_bench_request_send())?.disabled).toBe(true);
  await write('Escreva um aviso.');
  await press(m.native_bench_request_send());
  await until(() => expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'request', run: 'r9' } }));
  expect(calls('POST', '/api/bench/requests').map((x) => x.body)).toEqual([{ request_id: 'req-1', competitors: ['c1', 'c2', 'c3', 'c4'], text: 'Escreva um aviso.' }]);
  // Os agentes ficam para o próximo; o texto, não.
  await until(() => expect(field()?.value).toBe(''));
  expect(button(m.native_bench_request_swap({ name: 'Alfa' }))).toBeTruthy();
});

it('o que foi escrito é gravado ao sair e volta ao reabrir', async () => {
  await openAsk();
  await write('Um pedido pela metade');
  await act(async () => root.unmount());
  await vi.waitFor(() => expect(draft.new_request?.text).toBe('Um pedido pela metade'), { timeout: 5000 });
  resetKept();
  root = createRoot(container);
  await openAsk();
  await until(() => expect(field()?.value).toBe('Um pedido pela metade'));
});

it('rascunho mudado noutro aparelho não barra o envio: vai por cima da versão nova', async () => {
  await openAsk();
  await write('oi');
  draft = { ...draft, revision: 8, ask_request_id: 'req-8' };
  await press(m.native_bench_request_send());
  await until(() => expect(calls('POST', '/api/bench/requests').map((x) => x.body?.request_id)).toEqual(['req-8']));
  expect(calls('PUT', '/api/bench/draft').some((x) => x.body?.expected_revision === 8)).toBe(true);
});

it('com seis agentes não dá para pôr outro; tirando um, volta a dar', async () => {
  draft.new_request = { competitors: ['c1', 'c2', 'c3', 'c4', 'c5', 'c6'], text: '' };
  await openAsk();
  await until(() => expect(text()).toContain(m.native_bench_request_goes_to({ count: '6' })));
  expect(button(m.native_bench_agent_add())).toBeUndefined();
  await press(m.native_bench_request_swap({ name: 'Fox' }));
  await press(m.native_bench_agent_remove({ nome: 'Fox' }));
  await until(() => expect(button(m.native_bench_agent_add())).toBeTruthy());
  expect(text()).toContain(m.native_bench_request_goes_to({ count: '5' }));
});

it('trocar o modelo cria o agente no servidor e põe no lugar do antigo', async () => {
  await openAsk();
  await press(m.native_bench_request_swap({ name: 'Alfa' }));
  // Conta e modelos sem resposta não travam o resto da folha.
  await press(m.native_bench_agent_effort());
  override['POST /api/bench/competitors/variant'] = json({ id: 'c9', name: 'Alfa alto' });
  await press(benchEffortName('high'));
  await until(() => expect(button(m.native_bench_request_swap({ name: 'Alfa alto' }))).toBeTruthy());
  expect(calls('POST', '/api/bench/competitors/variant').map((x) => x.body)).toEqual([expect.objectContaining({ from: 'c1', harness: 'codex', model: 'm1', effort: 'high' })]);
  // O servidor apaga o agente que rascunho nenhum cita: a troca é gravada na hora.
  await until(() => expect(draft.new_request?.competitors).toEqual(['c9', 'c2', 'c3', 'c4']));
});

it('a fala entra no campo depois do que já estava escrito', async () => {
  override['POST /api/dictation/transcribe'] = json({ text: 'com um gráfico' });
  await openAsk();
  await write('Faça um painel');
  await press(m.composer_gravar_audio());
  // Gravando, o botão de enviar vira o Pronto.
  expect(button(m.native_bench_request_send())).toBeUndefined();
  await press(m.native_bench_request_voice_done());
  await until(() => expect(field()?.value).toBe('Faça um painel com um gráfico'));
  expect(calls('POST', '/api/bench/requests')).toEqual([]);
});

it('a fala que não virou texto vai como arquivo do pedido, só com o pedido de transcrição, e continua ali se o envio falhar', async () => {
  override['POST /api/dictation/transcribe'] = refusal('audio_format', 400);
  override['POST /api/bench/requests'] = refusal('busy', 409);
  await openAsk();
  await until(() => expect(field()).toBeTruthy());
  await press(m.composer_gravar_audio());
  await press(m.native_bench_request_voice_done());
  await until(() => expect(text()).toContain(m.dictation_goes_as_audio()));
  await press(m.native_bench_request_send());
  await until(() => expect(calls('POST', '/api/bench/requests')).toHaveLength(1));
  await until(() => expect(button(m.native_bench_request_send())?.disabled).toBe(false));
  expect(text()).toContain(m.dictation_goes_as_audio());
  delete override['POST /api/bench/requests'];
  await press(m.native_bench_request_send());
  await until(() => expect(calls('POST', '/api/bench/requests')).toHaveLength(2));
  expect(calls('POST', '/api/bench/requests')[1].body).toMatchObject({ text: `fala.m4a: ${m.dictation_audio_request()}`, files: [{ file: 'u1.png', name: 'fala.m4a' }] });
  await until(() => expect(text()).not.toContain(m.dictation_goes_as_audio()));
});

it('a fala que entrou no campo fica no aparelho até o servidor gravar, e volta ao reabrir o app', async () => {
  override['POST /api/dictation/transcribe'] = json({ text: 'fala ditada' });
  override['PUT /api/bench/draft'] = refusal('busy', 500);
  await openAsk();
  await until(() => expect(field()).toBeTruthy());
  await press(m.composer_gravar_audio());
  await press(m.native_bench_request_voice_done());
  await until(() => expect(field()?.value).toBe('fala ditada'));
  await act(async () => root.unmount());
  resetKept();
  delete override['PUT /api/bench/draft'];
  root = createRoot(container);
  await openAsk();
  await until(() => expect(field()?.value).toBe('fala ditada'));
  await until(() => expect(draft.new_request?.text).toBe('fala ditada'));
});

it('trocar de servidor no meio da gravação não apaga do aparelho o que ainda não foi', async () => {
  await openAsk();
  await until(() => expect(field()).toBeTruthy());
  let answer!: (response: Response) => void;
  override['PUT /api/bench/draft'] = () => new Promise<Response>((resolve) => { answer = resolve; });
  await write('primeiro');
  await until(() => expect(calls('PUT', '/api/bench/draft')).toHaveLength(1));
  await write('primeiro e segundo');
  // A tela relê e grava outra vez depois da troca: quem responde aqui é a primeira gravação.
  const first = answer;
  await act(async () => { keptServerSwitched(); });
  await act(async () => { first(json({ ...draft, revision: 2, new_request: { competitors: [], text: 'primeiro' } })()); });
  expect(JSON.parse(phone.get('bench.draft.v1:casa')!).text).toBe('primeiro e segundo');
});

it('cada fala que vai como arquivo tem o nome dela e conta no limite de anexos', async () => {
  const picked = Array.from({ length: BENCH_REQUEST_MAX_FILES - 1 }, (_, i) => ({ file: `f${i}.png`, name: i === 1 ? 'FALA.M4A' : `foto-${i}.png` }));
  draft.new_request = { competitors: ['c1', 'c2', 'c3', 'c4'], text: '', files: picked };
  override['POST /api/dictation/transcribe'] = refusal('audio_format', 400);
  const speak = async () => {
    await press(m.composer_gravar_audio());
    await press(m.native_bench_request_voice_done());
  };
  await openAsk();
  await until(() => expect(field()).toBeTruthy());
  await speak();
  await until(() => expect(button(m.native_bench_request_send())?.disabled).toBe(false));
  await speak();
  await until(() => expect(text()).toContain(m.assistant_attachments_max({ max: BENCH_REQUEST_MAX_FILES })));
  expect(button(m.native_bench_request_send())?.disabled).toBe(true);
  await press(m.bench_request_remove_file({ name: 'foto-0.png' }));
  await press(m.native_bench_request_send());
  await until(() => expect(calls('POST', '/api/bench/requests')).toHaveLength(1));
  const names = (calls('POST', '/api/bench/requests')[0].body?.files as { name: string }[]).map((f) => f.name);
  expect(names.slice(-2)).toEqual(['fala-2.m4a', 'fala-3.m4a']);
});

it('o anexo sobe ao ser escolhido e vai no pedido; falhou, diz qual e deixa tentar de novo', async () => {
  override[`POST ${UPLOADS}`] = refusal('too_big', 413, {}, 'arquivo grande demais');
  await openAsk();
  await write('Veja a foto');
  await press(m.composer_adicionar_ao_chat());
  await press('pick-image');
  await until(() => expect(text()).toContain('foto.png'));
  await until(() => expect(button(m.bench_mobile_retry())).toBeTruthy());
  expect(button(m.native_bench_request_send())?.disabled).toBe(true);
  delete override[`POST ${UPLOADS}`];
  await press(m.bench_mobile_retry());
  await until(() => expect(button(m.bench_request_remove_file({ name: 'foto.png' }))).toBeTruthy());
  await press(m.native_bench_request_send());
  await until(() => expect(calls('POST', '/api/bench/requests').map((x) => x.body?.files)).toEqual([[{ file: 'u1.png', name: 'foto.png' }]]));
});

it('o envio que falha depois de trocar de aba diz a falha na volta', async () => {
  let answerUpload = (_: Response) => {};
  override[`POST ${UPLOADS}`] = () => new Promise((resolve) => { answerUpload = resolve; });
  await openAsk();
  await press(m.composer_adicionar_ao_chat());
  await press('pick-image');
  await until(() => expect(calls('POST', UPLOADS)).toHaveLength(1));
  await press(m.native_bench_request_tab_list());
  await press(m.native_bench_request_tab_ask());
  await until(() => expect(text()).toContain('foto.png'));
  await act(async () => answerUpload(refusal('too_big', 413, {}, 'arquivo grande demais')()));
  await until(() => expect(text()).toContain('arquivo grande demais'));
  delete override[`POST ${UPLOADS}`];
  await press(m.bench_mobile_retry());
  await until(() => expect(button(m.bench_request_remove_file({ name: 'foto.png' }))).toBeTruthy());
});

it('a releitura que chega depois da gravação não apaga o que foi escrito', async () => {
  await openAsk();
  await until(() => expect(field()).toBeTruthy());
  let answerAgents = (_: Response) => {};
  override['GET /api/bench/competitors'] = () => new Promise((resolve) => { answerAgents = resolve; });
  nav.focus += 1;
  await render();
  await until(() => expect(calls('GET', '/api/bench/draft')).toHaveLength(2));
  await write('escrito durante a leitura');
  await vi.waitFor(() => expect(draft.new_request?.text).toBe('escrito durante a leitura'), { timeout: 5000 });
  await act(async () => answerAgents(json({ competitors: competitors.map((x) => ({ ...x, name: `${x.name} novo` })) })()));
  await until(() => expect(button(m.native_bench_request_swap({ name: 'Alfa novo' }))).toBeTruthy());
  expect(field()?.value).toBe('escrito durante a leitura');
});

it('com uma rodada andando o pedido espera; a recusa do servidor aparece e o texto fica', async () => {
  await openAsk();
  await write('oi');
  await feed({ active: run() as unknown as BenchEvent['active'] });
  await until(() => expect(text()).toContain(m.native_bench_new_one_at_a_time()));
  expect(button(m.native_bench_request_send())?.disabled).toBe(true);
  await feed();
  override['POST /api/bench/requests'] = refusal('bench_bad_request', 400, {}, 'a pasta não é um repositório');
  await press(m.native_bench_request_send());
  await until(() => expect(text()).toContain('a pasta não é um repositório'));
  expect(field()?.value).toBe('oi');
  expect(nav.push).not.toHaveBeenCalled();
});

it('os pedidos anteriores dizem em que pé estão e abrem', async () => {
  overview.requests = [listed(), listed({ run_id: 'r8', title: 'Página de preços', stage: 'revealed', picked: { choice: 'answer', name: 'Gama', harness: 'codex' } })];
  await openAsk();
  await press(`Escreva um aviso., ${m.native_bench_request_to_pick()}`);
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'request', run: 'r9' } });
  expect(button(`Página de preços, ${m.native_bench_request_won({ name: 'Gama' })}`)).toBeTruthy();
});

it('servidor sem a rota pede para atualizar, e a lista pronta continua à mão', async () => {
  delete overview.requests;
  await openAsk();
  await until(() => expect(text()).toContain(m.native_bench_request_old_server()));
  expect(field()).toBeNull();
  await press(m.native_bench_request_tab_list());
  await until(() => expect(text()).toContain(m.bench_mobile_duel_desktop_only()));
});

it('a Bancada leva ao pedido e, com um andando, não busca o detalhe que diria de quem é cada resposta', async () => {
  overview = { ...overview, active: run(), requests: [listed({ stage: 'creating', phase: 'running' })] };
  await render();
  await press(m.bench_request_open());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'request', run: 'r9' } });
  await press(m.native_bench_request_tab_ask());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'requests' } });
  expect(calls('GET', '/api/bench/runs/r9')).toEqual([]);
});

it('enquanto criam, conta as prontas pela letra e o Parar pede confirmação', async () => {
  overview.active = run();
  request = asked({ phase: 'running', stage: 'creating', answers: [answer('p1', { agent_s: 240, kind: null, text: null }),
    answer('p2', { state: 'working', step: 'page', since_ts: NOW - 300 }), answer('p3', { state: 'queue' })] });
  await openRequest();
  await until(() => expect(text()).toContain(benchReady(1, 3)));
  for (const line of [m.native_bench_request_leave(), m.native_bench_request_wait_ready(), m.native_bench_request_wait_page(), m.native_bench_request_wait_queue(), benchElapsed(240),
    m.bench_mobile_since({ tempo: benchElapsed(300) })]) expect(text()).toContain(line);
  for (const name of NAMES) expect(text()).not.toContain(name);
  await press(m.bench_mobile_stop());
  expect(text()).toContain(m.native_bench_request_stop_title());
  expect(calls('POST', '/api/bench/runs/r9/stop')).toEqual([]);
});

it('interrompido, diz o motivo, continua dali e deixa decidir sobre o agente pausado', async () => {
  overview.interrupted = run({ state: 'interrupted', error: 'a máquina reiniciou', paused: [{ competitor: 'c2', reason: 'conta sem saldo', since_ts: NOW - 30 }] });
  request = asked({ phase: 'interrupted', stage: 'creating', answers: [answer('p1'), answer('p2', { state: 'queue' })] });
  override['POST /api/bench/runs/r9/continue'] = json({});
  await openRequest();
  await until(() => expect(text()).toContain('a máquina reiniciou'));
  for (const line of [m.native_bench_request_halted(), 'conta sem saldo', m.native_bench_request_paused_note()]) expect(text()).toContain(line);
  for (const label of [m.bench_mobile_retry(), m.bench_mobile_drop()]) expect(button(label), label).toBeTruthy();
  await press(m.native_bench_continue());
  await until(() => expect(calls('POST', '/api/bench/runs/r9/continue')).toHaveLength(1));
});

it('a parada que o resumo não traz diz o motivo pelo detalhe da rodada', async () => {
  request = asked({ phase: 'interrupted', stage: 'creating' });
  override['GET /api/bench/runs/r9'] = refusal('internal', 500, {}, 'servidor ocupado');
  await openRequest();
  await until(() => expect(text()).toContain('servidor ocupado'));
  expect(button(m.native_bench_continue()), 'sem o motivo, não se oferece continuar').toBeUndefined();
  override['GET /api/bench/runs/r9'] = json({ summary: run({ state: 'interrupted', error: 'passou do teto', capped: true }), execs: [] });
  await press(m.bench_mobile_retry());
  await until(() => expect(text()).toContain('passou do teto'));
  expect(button(m.native_bench_continue())).toBeUndefined();
});

it('sem o resumo da Bancada, o motivo da parada ainda vem do detalhe da rodada', async () => {
  request = asked({ phase: 'interrupted', stage: 'creating' });
  override[`GET ${OVERVIEW}`] = refusal('internal', 500, {}, 'resumo fora');
  override['GET /api/bench/runs/r9'] = json({ summary: run({ state: 'interrupted', error: 'passou do teto', capped: true }), execs: [] });
  await openRequest();
  await until(() => expect(text()).toContain('passou do teto'));
  expect(button(m.native_bench_continue())).toBeUndefined();
});

it('parado pelo teto de gasto, manda para o computador', async () => {
  overview.interrupted = run({ state: 'interrupted', error: 'passou do teto', capped: true });
  request = asked({ phase: 'interrupted', stage: 'creating' });
  await openRequest();
  await until(() => expect(text()).toContain('passou do teto'));
  expect(text()).toContain(m.bench_mobile_continue_desktop());
  expect(button(m.native_bench_continue())).toBeUndefined();
});

it('escolhe entre texto e página no mesmo pedido, sem botão na que falhou e sem nome nenhum', async () => {
  await openRequest();
  await until(() => expect(text()).toContain('texto p1'));
  expect(text()).toContain(m.native_bench_request_names_later());
  expect(button(m.native_bench_request_like({ letter: 'A' }))).toBeTruthy();
  await press(letter('B'));
  await until(() => expect(pages()).toEqual(['p2']));
  await press(m.native_bench_request_enlarge({ letter: 'B' }));
  await until(() => expect(pages()).toEqual(['p2', 'p2']));
  await press(m.native_close());
  await press(letter('C'));
  await until(() => expect(text()).toContain(m.native_bench_request_failed()));
  expect(button(m.native_bench_request_like({ letter: 'C' }))).toBeUndefined();
  for (const name of NAMES) expect(text()).not.toContain(name);
});

it('a página que não abre diz por quê e tenta de novo', async () => {
  override['GET /api/bench/duels/r9/pages/p2'] = json({ detail: { code: 'x', msg: 'sem a página' } }, 500);
  await openRequest();
  await press(letter('B'));
  await until(() => expect(button(m.bench_mobile_retry())).toBeTruthy());
  expect(button(m.native_bench_request_like({ letter: 'B' }))?.disabled, 'não se escolhe a página que não se viu').toBe(true);
  delete override['GET /api/bench/duels/r9/pages/p2'];
  await press(m.bench_mobile_retry());
  await until(() => expect(pages()).toEqual(['p2']));
});

it('a página que cai não se escolhe até reabrir', async () => {
  await openRequest();
  await press(letter('B'));
  const like = m.native_bench_request_like({ letter: 'B' });
  await until(() => expect(button(like)?.disabled).toBe(false));
  await act(async () => (web.props.at(-1)!.onRenderProcessGone as () => void)());
  expect(button(like)?.disabled).toBe(true);
  await press(m.bench_mobile_duel_page_reopen());
  await until(() => expect(button(like)?.disabled).toBe(false));
});

it('escolher revela quem fez, com o motivo da que falhou, a conversa e o texto para copiar', async () => {
  await openRequest();
  await press(m.native_bench_request_like({ letter: 'A' }));
  await until(() => expect(text()).toContain(m.native_bench_request_won({ name: 'Alfa' })));
  expect(calls('POST', `${REQUEST}/pick`).map((x) => x.body)).toEqual([{ choice: 'answer', answer: 'p1' }]);
  expect(text()).toContain(m.native_bench_request_counts());
  expect(text()).toContain(benchElapsed(240));
  await press(m.native_copy());
  expect(clipboard.setStringAsync).toHaveBeenCalledWith('texto p1');
  await press(m.native_bench_request_open_chat());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'request-chat', run: 'r9', answer: 'p1' } });
  await press(letter('B'));
  await until(() => expect(button(m.native_bench_request_download())).toBeTruthy());
  await press(letter('C'));
  await until(() => expect(text()).toContain(m.native_bench_duel_reason_answer()));
  await press(m.native_bench_request_another());
  expect(nav.replace).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'requests' } });
});

it('escolher de novo volta às letras e avisa que os nomes já foram vistos', async () => {
  request = reveal({ choice: 'tie', answer: null }, 4);
  await openRequest();
  await until(() => expect(text()).toContain(m.native_bench_request_tie()));
  await press(m.native_bench_request_pick_again());
  await until(() => expect(text()).toContain(m.native_bench_request_seen()));
  expect(calls('POST', `${REQUEST}/restart`).map((x) => x.body)).toEqual([{ revision: 4 }]);
  expect(text()).not.toContain('Alfa');
});

it('sem nenhuma pronta, avisa e só deixa ver o que houve', async () => {
  request = asked({ answers: ['p1', 'p2'].map((id) => answer(id, { state: 'failed', kind: null, text: null })) });
  await openRequest();
  await until(() => expect(text()).toContain(m.native_bench_request_nothing()));
  expect(button(m.native_bench_duel_tie())).toBeUndefined();
  await press(m.native_bench_request_see_why());
  await until(() => expect(text()).toContain(m.native_bench_duel_reason_answer()));
  expect(calls('POST', `${REQUEST}/pick`).map((x) => x.body)).toEqual([{ choice: 'none' }]);
  expect(text()).toContain(m.native_bench_request_not_counts());
});

it('outro aparelho escolheu antes: a recusa traz o pedido de agora', async () => {
  await openRequest();
  await until(() => expect(text()).toContain('texto p1'));
  const now = reveal({ choice: 'answer', answer: 'p2' }, 5);
  override[`POST ${REQUEST}/pick`] = refusal('bench_duel_vote_conflict', 409, { duel: now });
  request = now;
  await press(m.native_bench_request_like({ letter: 'A' }));
  await until(() => expect(text()).toContain(m.native_bench_request_won({ name: 'Beta' })));
  expect(text()).toContain(m.native_bench_request_other_device());
});

it('a revisão nova que chega no evento relê o pedido aberto', async () => {
  await openRequest();
  await until(() => expect(text()).toContain('texto p1'));
  request = reveal({ choice: 'none', answer: null }, 2);
  await feed({ duel: { run_id: 'r9', revision: 2 } });
  await until(() => expect(text()).toContain(m.native_bench_request_none()));
  expect(text()).toContain(m.native_bench_request_not_counts());
});

it('sem conexão, o motivo aparece com Tentar de novo', async () => {
  override[`GET ${REQUEST}`] = refusal('internal', 500, {}, 'servidor ocupado');
  await openRequest();
  await until(() => expect(text()).toContain('servidor ocupado'));
  delete override[`GET ${REQUEST}`];
  await press(m.orq_panel_retry());
  await until(() => expect(text()).toContain('texto p1'));
});
