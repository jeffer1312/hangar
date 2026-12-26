import type { AnswerItem, AskQuestionPayload, ChatEvent, EventSourceLike, Server, SessionInfo, StateEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import data from './demoData.json';

// Quem não tem servidor (e a revisão das lojas) usa este endereço: ele responde dentro do app, sem rede.
export const DEMO_BASE_URL = 'http://127.0.0.1:1';
export const DEMO_TOKEN = 'demo';

type Listener = (ev: { data: string; lastEventId?: string }) => void;

interface DemoText {
  sessions: {
    name: string; provider: string; cwd: string; branch: string; state: string; label?: string; ago: number;
    chat: { kind: string; ago: number; text?: string; tool_name?: string; tool_use_id?: string; tool_input?: Record<string, unknown>; result?: string }[];
  }[];
  ask: { header: string; question: string; options: { label: string; description: string; code: string; final: string }[] };
  edit: { label: string; file: string; old: string; result: string };
  permission: { question: string; options: string[] };
  test: { label: string; command: string; result: string };
  denied: string;
  answered: string;
  unavailable: string;
}
const TEXTS: Record<'pt' | 'en', DemoText> = data;

type Stage = 'asking' | 'editing' | 'permission' | 'testing' | 'done' | 'denied';
interface DemoSession {
  info: SessionInfo;
  events: ChatEvent[];
  stage: Stage;
  /** A frase que fecha o roteiro, da opção escolhida. */
  final: string;
  timers: Set<ReturnType<typeof setTimeout>>;
}
interface Demo { text: DemoText; reply: string; sessions: Map<string, DemoSession> }

const STEP_MS = 1300;
const REPLY_MS = 800;
const ASK_ID = 'demo-ask';
const REPLY_PREFIX = 'demo-reply-';

const now = () => Math.floor(Date.now() / 1000);
let seq = 0;
const nextId = (prefix = 'demo-') => `${prefix}${++seq}`;

// Só na memória: fechar o app recomeça. O idioma é o do primeiro uso, para o roteiro não misturar os dois.
let current: Demo | null = null;
function demo(): Demo {
  if (current) return current;
  const text = TEXTS[getLocale()];
  const sessions = new Map(text.sessions.map(({ ago, chat, state, label, ...rest }) => {
    const session: DemoSession = {
      info: { ...rest, state: 'idle', headless: true, tracked: true, last_activity: now() - ago } as SessionInfo,
      events: chat.map(({ ago: at, ...event }) => ({ ...event, id: nextId(), ts: now() - at }) as ChatEvent),
      stage: state === 'awaiting_input' ? 'asking' : 'done', final: '', timers: new Set(),
    };
    setLive(session, state === 'awaiting_input'
      ? { state: 'awaiting_input', question: text.ask.question, options: text.ask.options.map((option) => option.label), interaction_id: ASK_ID }
      : { state: state === 'working' ? 'working' : 'idle', label });
    return [rest.name, session] as const;
  }));
  current = { text, reply: m.demo_example_body(), sessions };
  return current;
}

export function _resetDemoForTests(): void {
  current?.sessions.forEach(clearTimers);
  current = null;
}

function clearTimers(session: DemoSession) {
  session.timers.forEach(clearTimeout);
  session.timers.clear();
}

type Live = Pick<SessionInfo, 'state'> & Partial<Pick<SessionInfo, 'label' | 'question' | 'options' | 'interaction_id'>>;

/** O estado vivo da linha e do chat; o que não veio some, e parada ela mostra a última resposta. */
function setLive(session: DemoSession, live: Live) {
  const last = live.state === 'idle' ? session.events.findLast((event) => event.kind === 'assistant_msg') : undefined;
  Object.assign(session.info, { label: null, question: null, options: null, interaction_id: null,
    // A linha da lista mostra o texto cru.
    last_reply: last?.text?.replace(/[*`]/g, '') ?? null, last_reply_at: last?.ts ?? null }, live);
}

const listOf = () => [...demo().sessions.values()].map((session) => session.info);
const stateOf = ({ info }: DemoSession): StateEvent => ({ session: info.name, state: info.state, headless: true,
  label: info.label, question: info.question, options: info.options, interaction_id: info.interaction_id });

function askForm(): AskQuestionPayload {
  const { header, question, options } = demo().text.ask;
  return { provider: 'claude', interaction_id: ASK_ID,
    questions: [{ header, question, multiSelect: false, options: options.map(({ label, description }) => ({ label, description })) }] };
}

class DemoEventSource implements EventSourceLike {
  readyState = 1;
  onerror: ((ev: unknown) => void) | null = null;
  onopen: ((ev: unknown) => void) | null = null;
  private listeners = new Map<string, Set<Listener>>();
  private ping = setInterval(() => this.emit('ping', {}), 10_000);

  constructor(readonly session: string | null) {
    sources.add(this);
    // Quem abriu só registra os ouvintes depois do retorno.
    setTimeout(() => {
      if (this.readyState === 2) return;
      this.onopen?.({ type: 'open' });
      if (session === null) { this.emit('sessions', listOf()); return; }
      const opened = demo().sessions.get(session);
      if (!opened) return;
      // Depois de uma resposta escrita à mão a identidade é outra e quem pergunta são os botões da conversa.
      if (opened.info.interaction_id === ASK_ID) this.emit('ask_question', askForm());
      this.emit('state', stateOf(opened));
    }, 0);
  }

  addEventListener(type: string, fn: Listener) {
    const set = this.listeners.get(type) ?? new Set<Listener>();
    this.listeners.set(type, set.add(fn));
  }

  removeEventListener(type: string, fn: Listener) {
    this.listeners.get(type)?.delete(fn);
  }

  close() {
    this.readyState = 2;
    clearInterval(this.ping);
    sources.delete(this);
  }

  emit(type: string, payload: unknown) {
    const data = JSON.stringify(payload);
    this.listeners.get(type)?.forEach((fn) => fn({ data }));
  }
}

const sources = new Set<DemoEventSource>();

function publish(session: string | null, type: string, payload: unknown) {
  sources.forEach((source) => { if (source.session === session) source.emit(type, payload); });
}

function record(session: DemoSession, event: Omit<ChatEvent, 'id' | 'ts'>, id = nextId()) {
  const full: ChatEvent = { ...event, id, ts: now() };
  session.events.push(full);
  publish(session.info.name, 'message', full);
}

function move(session: DemoSession, live: Live) {
  setLive(session, live);
  session.info.last_activity = now();
  publish(session.info.name, 'state', stateOf(session));
  publish(null, 'sessions', listOf());
}

function later(session: DemoSession, ms: number, run: () => void) {
  const timer = setTimeout(() => { session.timers.delete(timer); run(); }, ms);
  session.timers.add(timer);
}

/** Texto digitado: a resposta diz que o agente é de exemplo e o roteiro segue de onde estava. */
function reply(session: DemoSession, text?: string) {
  const wasIdle = session.info.state === 'idle';
  later(session, REPLY_MS, () => {
    record(session, { kind: 'assistant_msg', text: demo().reply }, nextId(REPLY_PREFIX));
    if (wasIdle) move(session, { state: 'idle' });
  });
  if (text) record(session, { kind: 'user_msg', text });
  if (wasIdle) move(session, { state: 'working' });
}

/** Avança o roteiro; `false` quando a etapa não tem essa opção. */
function choose(session: DemoSession, index: number): boolean {
  const { ask, edit, permission, test, denied } = demo().text;
  if (session.stage === 'asking') {
    const option = ask.options[index];
    if (!option) return false;
    session.stage = 'editing';
    session.final = option.final;
    later(session, STEP_MS, () => {
      record(session, { kind: 'tool_result', tool_use_id: 'demo-edit', result: edit.result });
      session.stage = 'permission';
      move(session, { state: 'awaiting_input', question: permission.question, options: permission.options, interaction_id: nextId() });
    });
    publish(session.info.name, 'ask_question', null);
    record(session, { kind: 'user_msg', text: option.label });
    record(session, { kind: 'tool_use', tool_name: 'Edit', tool_use_id: 'demo-edit',
      tool_input: { file_path: edit.file, old_string: edit.old, new_string: option.code } });
    move(session, { state: 'working', label: edit.label });
    return true;
  }
  if (session.stage !== 'permission' || index < 0 || index > 1) return false;
  if (index === 1) {
    session.stage = 'denied';
    record(session, { kind: 'assistant_msg', text: denied });
    move(session, { state: 'idle' });
    return true;
  }
  session.stage = 'testing';
  later(session, STEP_MS, () => {
    record(session, { kind: 'tool_result', tool_use_id: 'demo-test', result: test.result });
    record(session, { kind: 'assistant_msg', text: session.final });
    session.stage = 'done';
    move(session, { state: 'idle' });
  });
  record(session, { kind: 'tool_use', tool_name: 'Bash', tool_use_id: 'demo-test', tool_input: { command: test.command } });
  move(session, { state: 'working', label: test.label });
  return true;
}

function stop(session: DemoSession) {
  clearTimers(session);
  if (session.stage === 'permission') { choose(session, 1); return; }
  if (session.info.state === 'idle') return;
  if (session.stage === 'asking') publish(session.info.name, 'ask_question', null);
  session.stage = 'done';
  record(session, { kind: 'notice', text: 'interrupted' });
  move(session, { state: 'idle' });
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const unavailable = () => json({ detail: demo().text.unavailable }, 404);

const VOICE_MODEL = { model: null, effort: 'low', tier: null };
const VOICE_SETTINGS = {
  enabled: false, codex: false, jev: false, voices: [], call: { active: false, client: null },
  settings: { voice: null, codex_account: 'demo', organizer: { direct: VOICE_MODEL, plan: VOICE_MODEL } },
};

interface DemoBody { text?: string; option?: number; interaction_id?: string; answers?: AnswerItem[] }

function answer(session: DemoSession, action: 'answer' | 'select', body: DemoBody): Response {
  const { question, options, interaction_id } = session.info;
  const stale = () => json({ detail: demo().text.answered }, 409);
  if (!interaction_id || body.interaction_id !== interaction_id) return stale();
  const given = body.answers?.[0];
  if (action === 'answer' && given?.kind !== 'option') {
    // Identidade nova: a folha sai e a mesma pergunta continua nos botões da conversa, embaixo da resposta.
    move(session, { state: 'awaiting_input', question, options, interaction_id: nextId() });
    reply(session, given?.kind === 'text' ? given.value : undefined);
    return json({ ok: true });
  }
  const index = action === 'select' ? (body.option ?? 0) - 1 : given?.kind === 'option' ? given.indices[0] ?? -1 : -1;
  return choose(session, index) ? json({ ok: true }) : stale();
}

function route(path: string, init?: RequestInit): Response {
  if (path === '/api/sessions') return !init?.method || init.method === 'GET' ? json(listOf()) : unavailable();
  if (path === '/api/config') return json({ campos: {}, somente_leitura: {} });
  if (path === '/api/peers/identificador') return json({ identificador: 'demo' });
  // Sem Codex o botão de voz some; um 404 aqui viraria "Falha" vermelho no topo da lista.
  if (path === '/api/voice/settings') return json(VOICE_SETTINGS);
  const [, name, action] = path.match(/^\/api\/sessions\/([^/]+)\/(history|input|steer|answer|select|interrupt)$/) ?? [];
  const session = name ? demo().sessions.get(decodeURIComponent(name)) : undefined;
  if (!session) return unavailable();
  if (action === 'history') return json(session.events);
  const body: DemoBody = init?.body ? JSON.parse(String(init.body)) : {};
  if (action === 'answer' || action === 'select') return answer(session, action, body);
  if (action === 'interrupt') stop(session);
  else reply(session, body.text);
  return json({ ok: true, delivered: true });
}

const pathOf = (url: string) => url.slice(DEMO_BASE_URL.length).split('?')[0];

export const isDemoUrl = (url: string) => url.startsWith(`${DEMO_BASE_URL}/`);
export const isDemoServer = (server: Pick<Server, 'baseUrl'>) => isDemoUrl(`${server.baseUrl}/`);
/** A demonstração nunca divide a lista com outra entrada: ela sai quando a primeira chega. */
export const hasDemo = (servers: readonly Pick<Server, 'baseUrl'>[]) => servers.some(isDemoServer);
/** O roteiro vai andar sozinho daqui a pouco. */
export const isDemoBusy = (name: string) => !!current?.sessions.get(name)?.timers.size;
/** A resposta da demonstração a um texto digitado. */
export const isDemoReply = (event: Pick<ChatEvent, 'id'> | undefined) => !!event?.id.startsWith(REPLY_PREFIX);

export function installDemoFetch(): void {
  const real = globalThis.fetch.bind(globalThis);
  globalThis.fetch = (input, init) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    return isDemoUrl(url) ? Promise.resolve(route(pathOf(url), init)) : real(input, init);
  };
}

export function openDemoEventSource(url: string): EventSourceLike {
  const [, name] = pathOf(url).match(/^\/api\/sessions\/([^/]+)\/events$/) ?? [];
  return new DemoEventSource(name && name !== 'events' ? decodeURIComponent(name) : null);
}
