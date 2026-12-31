import { probeServerResponse } from './api';
import { memoryPlace, memoryPlaces, memorySettings, projectPlace, type MemoryPlaceId } from './privateMemory';
import type { Server } from './servers';

/** IDs dos peers da máquina da chamada, não os IDs locais do aparelho. */
export type LiveVoiceScreen = { server: string; name: string } | null;
export type LiveVoiceMode = 'direto' | 'planejar';
export type LiveVoicePhase = 'connecting' | 'live' | 'closed';
export type LiveVoiceActivity = 'idle' | 'thinking' | 'searching' | 'working';
export type LiveVoiceRateWindow = { used_percent: number; resets_at: number | null } | null;
export interface LiveVoiceModel { model: string | null; effort: string; tier: string | null }
export type LiveVoiceStyle = 'conversational' | 'direct';
export const LIVE_VOICE_STYLES: readonly LiveVoiceStyle[] = ['conversational', 'direct'];
export interface LiveVoiceSettings {
  voice: string | null;
  codex_account: string;
  organizer: { direct: LiveVoiceModel; plan: LiveVoiceModel };
  /** Ausente: servidor anterior ao estilo, que o ignoraria; a tela esconde a escolha. */
  style?: LiveVoiceStyle;
  /** `codex` ou `google`. Ausente: servidor só com o Codex, ou convidado. */
  provider?: string;
}
/** `reason`: por que não serve agora (`codex_missing`, `no_account`, `google_missing`, `google_signed_out`, `google_terms`, `google_checking`). */
export interface LiveVoiceProvider { id: string; available: boolean; reason: string | null }
export interface LiveVoiceSettingsReply {
  enabled: boolean;
  codex: boolean;
  jev: boolean;
  voices: string[];
  /** Só o dono de um servidor que oferece a escolha recebe a lista. */
  providers?: LiveVoiceProvider[] | null;
  settings: LiveVoiceSettings;
  call: { active: boolean; client: string | null };
}
export interface VoiceMemory {
  id: string;
  kind: 'pessoa' | 'preferencia' | 'referencia' | 'projeto';
  text: string;
  learned: string;
  confirmed: string;
}
/** Quem fala cada linha dos bastidores: ele, a voz, o que foi repassado ao organizador, resultado de sessão, resposta dele. */
export const BACKSTAGE_KINDS = ['you', 'voice', 'heard', 'result', 'answer'] as const;
export type LiveVoiceBackstageKind = typeof BACKSTAGE_KINDS[number];
export interface LiveVoiceDone { id: number; text: string; asked: string | null; at: number; session: LiveVoiceScreen }
/** Ação sobre uma sessão que ainda corre. `session` nula: a sessão está nascendo. */
export interface LiveVoiceDoing { id: number; action?: string; text: string; session: LiveVoiceScreen }
/** A voz disse que fez e não fez. `action` nulo: sem alvo certo, só o aviso. */
export interface LiveVoiceUnfulfilled { id: number; text: string; action?: string | null; dismiss: string; session: LiveVoiceScreen }
export interface LiveVoiceState {
  phase: string;
  mode: 'direct' | 'plan' | null;
  activity: LiveVoiceActivity | null;
  /** O organizador travou numa resposta. Servidor antigo não manda. */
  stalled?: boolean;
  /** Sobe quando o áudio precisa de oferta nova. Servidor antigo não manda. */
  reoffer?: number;
  draft: string | null;
  error: { code: string; text: string } | null;
  plan: { path: string; markdown: string } | null;
  effective: { model: string | null; effort: string | null; tier: string | null } | null;
  context: { used: number; 'window': number | null } | null;
  limits: { five_hour: LiveVoiceRateWindow; seven_day: LiveVoiceRateWindow };
  /** `at`: ms em que a fala começou; `live`: ainda chegando. Servidor antigo não manda os dois. */
  backstage: { kind: LiveVoiceBackstageKind | null; text: string; at?: number; live?: boolean }[];
  thought: string;
  action: { kind: 'tool' | 'search' | 'command' | null; text: string } | null;
  progress?: string | null;
  followed: { server: string; name: string }[];
  /** Servidor antigo não manda: aí só `done` conta o que aconteceu. */
  doing?: LiveVoiceDoing | null;
  /** O que a voz fez nesta chamada, do mais novo ao mais velho. Servidor antigo não manda, nem `unfulfilled`. */
  done?: LiveVoiceDone[];
  unfulfilled?: LiveVoiceUnfulfilled | null;
  server: string;
  client: string;
  memory?: number;
}
export interface LiveVoiceAction { id: string; label: string; description: string }
export interface LiveVoiceHandlers {
  phase(phase: LiveVoicePhase): void;
  state(state: LiveVoiceState): void;
  failed(code: string, detail?: string): void;
  taken(): void;
  switchTo(target: { server: string; baseUrl: string | null; name: string }): boolean;
  /** Só a exibição recebe ganho; o protocolo leva RMS cru. */
  levels(levels: { input: number; output: number }): void;
  actions(): LiveVoiceAction[];
  runAction(id: string, arg: string | null): true | string;
}
export const LIVE_VOICE_CAPS = ['switch_session', 'hangar_actions', 'hangar_action'] as const;
export type LiveVoiceClientMessage =
  | { type: 'hello'; client: 'mobile' | 'pwa'; screen: LiveVoiceScreen; caps: readonly string[]; actions: LiveVoiceAction[] }
  | { type: 'offer'; sdp: string }
  | { type: 'live' | 'stop' | 'ping' }
  | { type: 'level'; input: number }
  | { type: 'screen'; screen: LiveVoiceScreen }
  | { type: 'tool_result'; call: number; ok: boolean; text: string }
  | { type: 'mode'; mode: LiveVoiceMode }
  | { type: 'unfulfilled'; id: number; run: boolean };
export type LiveVoiceServerMessage =
  | { type: 'answer'; sdp: string }
  | { type: 'state'; state: LiveVoiceState }
  | { type: 'tool'; call: number; name: string; args: unknown }
  | { type: 'pong' | 'taken' | 'closed' }
  | { type: 'error'; code: string; detail?: string };

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}
function finite(value: unknown): value is number { return typeof value === 'number' && Number.isFinite(value); }
function nullableString(value: unknown): value is string | null { return value === null || typeof value === 'string'; }
function nullableNumber(value: unknown): value is number | null { return value === null || finite(value); }
function model(value: unknown): value is LiveVoiceModel {
  return object(value) && nullableString(value.model) && typeof value.effort === 'string' && nullableString(value.tier);
}
function settings(value: unknown): value is LiveVoiceSettings {
  return object(value) && nullableString(value.voice) && typeof value.codex_account === 'string' && !!value.codex_account
    && object(value.organizer) && model(value.organizer.direct) && model(value.organizer.plan)
    && (value.style === undefined || LIVE_VOICE_STYLES.includes(value.style as LiveVoiceStyle))
    && (value.provider === undefined || typeof value.provider === 'string');
}
function provider(value: unknown): value is LiveVoiceProvider {
  return object(value) && typeof value.id === 'string' && typeof value.available === 'boolean' && nullableString(value.reason);
}
function settingsReply(value: unknown): value is LiveVoiceSettingsReply {
  return object(value) && typeof value.enabled === 'boolean' && typeof value.codex === 'boolean' && typeof value.jev === 'boolean'
    && Array.isArray(value.voices) && value.voices.every(v => typeof v === 'string') && settings(value.settings)
    && (value.providers == null || Array.isArray(value.providers) && value.providers.every(provider))
    && object(value.call) && typeof value.call.active === 'boolean' && nullableString(value.call.client);
}
function memory(value: unknown): value is VoiceMemory {
  return object(value) && typeof value.id === 'string' && typeof value.text === 'string'
    && typeof value.learned === 'string' && typeof value.confirmed === 'string'
    && (value.kind === 'pessoa' || value.kind === 'preferencia' || value.kind === 'referencia' || value.kind === 'projeto');
}
function rateWindow(value: unknown): value is LiveVoiceRateWindow {
  return value === null || object(value) && finite(value.used_percent) && nullableNumber(value.resets_at);
}
function screen(value: unknown): boolean {
  return object(value) && typeof value.server === 'string' && typeof value.name === 'string';
}
function done(value: unknown): value is LiveVoiceDone {
  return object(value) && finite(value.id) && typeof value.text === 'string' && nullableString(value.asked) && finite(value.at)
    && (value.session === null || screen(value.session));
}
function doing(value: unknown): value is LiveVoiceDoing {
  return object(value) && finite(value.id) && typeof value.text === 'string' && (value.session === null || screen(value.session));
}
function unfulfilled(value: unknown): value is LiveVoiceUnfulfilled {
  return object(value) && finite(value.id) && typeof value.text === 'string' && (value.action === undefined || nullableString(value.action)) && typeof value.dismiss === 'string'
    && (value.session === null || screen(value.session));
}
export function isLiveVoiceState(value: unknown): value is LiveVoiceState {
  if (!object(value)) return false;
  return typeof value.phase === 'string' && (value.mode === null || value.mode === 'direct' || value.mode === 'plan')
    && (value.activity === null || value.activity === 'idle' || value.activity === 'thinking' || value.activity === 'searching' || value.activity === 'working')
    && nullableString(value.draft)
    && (value.error === null || object(value.error) && typeof value.error.code === 'string' && typeof value.error.text === 'string')
    && (value.plan === null || object(value.plan) && typeof value.plan.path === 'string' && typeof value.plan.markdown === 'string')
    && (value.effective === null || object(value.effective) && nullableString(value.effective.model) && nullableString(value.effective.effort) && nullableString(value.effective.tier))
    && (value.context === null || object(value.context) && finite(value.context.used) && nullableNumber(value.context['window']))
    && object(value.limits) && rateWindow(value.limits.five_hour) && rateWindow(value.limits.seven_day)
    && Array.isArray(value.backstage) && value.backstage.every(v => object(v) && typeof v.text === 'string'
      && (v.kind === null || BACKSTAGE_KINDS.includes(v.kind as LiveVoiceBackstageKind))
      && (v.at === undefined || finite(v.at)) && (v.live === undefined || typeof v.live === 'boolean'))
    && typeof value.thought === 'string'
    && (value.action === null || object(value.action) && typeof value.action.text === 'string' && (value.action.kind === null || value.action.kind === 'tool' || value.action.kind === 'search' || value.action.kind === 'command'))
    && (value.progress === undefined || nullableString(value.progress))
    && Array.isArray(value.followed) && value.followed.every(screen)
    && (value.doing == null || doing(value.doing))
    && (value.done === undefined || Array.isArray(value.done) && value.done.every(done))
    && (value.unfulfilled == null || unfulfilled(value.unfulfilled))
    && typeof value.server === 'string' && typeof value.client === 'string'
    && (value.memory === undefined || finite(value.memory));
}

function neutralEnum(value: unknown, known: readonly string[]): unknown {
  return typeof value === 'string' && !known.includes(value) ? null : value;
}
function parseLiveVoiceState(value: unknown): LiveVoiceState | null {
  if (!object(value)) return null;
  // Enum futuro perde só a categoria, não os dados úteis da chamada.
  const state = {
    ...value,
    mode: neutralEnum(value.mode, ['direct', 'plan']),
    activity: neutralEnum(value.activity, ['idle', 'thinking', 'searching', 'working']),
    backstage: Array.isArray(value.backstage) ? value.backstage.map(item => object(item)
      ? { ...item, kind: neutralEnum(item.kind, BACKSTAGE_KINDS) } : item) : value.backstage,
    action: object(value.action) ? { ...value.action, kind: neutralEnum(value.action.kind, ['tool', 'search', 'command']) } : value.action,
    // Só enfeita a orbe: fora do formato, não derruba o retrato.
    ...(value.doing == null || doing(value.doing) ? {} : { doing: null }),
  };
  return isLiveVoiceState(state) ? state : null;
}

/** Corpo malformado nunca vira um retrato parcial aceito pelo cliente. */
export function parseLiveVoiceMessage(raw: string): LiveVoiceServerMessage | null {
  let value: unknown;
  try { value = JSON.parse(raw); } catch { return null; }
  if (!object(value)) return null;
  switch (value.type) {
    case 'answer': return typeof value.sdp === 'string' && value.sdp.trim() ? { type: 'answer', sdp: value.sdp } : null;
    case 'state': {
      const state = parseLiveVoiceState(value.state);
      return state ? { type: 'state', state } : null;
    }
    case 'tool': return Number.isSafeInteger(value.call) && finite(value.call) && value.call >= 0 && typeof value.name === 'string'
      ? { type: 'tool', call: value.call, name: value.name, args: value.args } : null;
    case 'error': return typeof value.code === 'string' && value.code && (value.detail == null || typeof value.detail === 'string')
      ? { type: 'error', code: value.code, detail: value.detail ?? undefined } : null;
    case 'pong': case 'taken': case 'closed': return { type: value.type };
    default: return null;
  }
}

export class LiveVoiceRequestError extends Error {
  constructor(readonly code: string, readonly detail?: string, readonly status?: number) {
    super(detail ? `${code}: ${detail}` : code);
    this.name = 'LiveVoiceRequestError';
  }
}
async function request(server: Server, path: string, init?: RequestInit): Promise<unknown> {
  const response = await probeServerResponse(server, path, init);
  let body: unknown;
  try { body = await response.json(); }
  catch { throw new LiveVoiceRequestError(response.ok ? 'invalid_response' : `http_${response.status}`, undefined, response.status); }
  if (!response.ok) {
    const root = object(body) ? body : {};
    const envelope = object(root.detail) ? root.detail : root;
    const code = typeof envelope.error_code === 'string' ? envelope.error_code
      : typeof envelope.code === 'string' ? envelope.code : `http_${response.status}`;
    const detail = typeof envelope.detail === 'string' ? envelope.detail
      : typeof envelope.message === 'string' ? envelope.message : typeof root.detail === 'string' ? root.detail : undefined;
    throw new LiveVoiceRequestError(code, detail, response.status);
  }
  return body;
}
export async function loadLiveVoiceSettings(server: Server, signal?: AbortSignal): Promise<LiveVoiceSettingsReply> {
  const value = await request(server, '/api/voice/settings', signal ? { signal } : undefined);
  if (!settingsReply(value)) throw new LiveVoiceRequestError('invalid_response');
  return value;
}
/** PUT inteiro: `null` é uma escolha, não um campo para omitir. */
export async function saveLiveVoiceSettings(server: Server, value: LiveVoiceSettings, signal?: AbortSignal): Promise<LiveVoiceSettings> {
  if (!settings(value)) throw new LiveVoiceRequestError('invalid_body');
  const reply = await request(server, '/api/voice/settings', { method: 'PUT', body: JSON.stringify(value), ...(signal ? { signal } : {}) });
  if (!object(reply) || !settings(reply.settings)) throw new LiveVoiceRequestError('invalid_response');
  return reply.settings;
}
export async function listVoiceMemory(server: Server, signal?: AbortSignal): Promise<VoiceMemory[]> {
  const value = await request(server, '/api/voice/memory', signal ? { signal } : undefined);
  if (!object(value) || !Array.isArray(value.entries) || !value.entries.every(memory)) throw new LiveVoiceRequestError('invalid_response');
  return value.entries;
}
export async function forgetVoiceMemory(server: Server, id: string, signal?: AbortSignal): Promise<void> {
  if (!id) throw new LiveVoiceRequestError('invalid_body');
  const value = await request(server, `/api/voice/memory/${encodeURIComponent(id)}`, { method: 'DELETE', ...(signal ? { signal } : {}) });
  if (!object(value) || value.ok !== true) throw new LiveVoiceRequestError('invalid_response');
}

export const liveVoiceByGoogle = (reply: LiveVoiceSettingsReply | null | undefined): boolean => reply?.settings.provider === 'google';

/** Por que a voz escolhida não liga agora; `null` = pronta. O login do Google ainda sem resposta não segura: a abertura confere. */
export function liveVoiceBlocked(reply: LiveVoiceSettingsReply): string | null {
  const google = liveVoiceByGoogle(reply);
  const row = reply.providers?.find(p => p.id === (google ? 'google' : 'codex'));
  if (row) return row.available || row.reason === 'google_checking' ? null : row.reason ?? 'disabled';
  if (!google && !reply.codex) return 'codex_missing';
  return reply.enabled ? null : google ? 'disabled' : 'no_account';
}

/** O servidor tem alguma voz para oferecer, ou uma que só espera a conta do Google (login, Termos ou a conferência). */
export function liveVoiceOffered(reply: LiveVoiceSettingsReply): boolean {
  return reply.codex || liveVoiceByGoogle(reply)
    || !!reply.providers?.some(p => p.id === 'google' && (p.available || p.reason === 'google_signed_out' || p.reason === 'google_terms' || p.reason === 'google_checking'));
}

/** Uma linha do resumo da Memória do Hangar: o lugar e o título da nota. `project`: nome do projeto, só em nota de projeto. */
export interface VoiceMemoryNote { place: 'pessoal' | 'conhecimento' | 'projeto'; project?: string; title: string }

/** O que a voz lembra pela Memória do Hangar. `null`: desligada, ausente ou fechada a quem pede; aí vale o arquivo da voz. */
export async function voiceMemorySummary(server: Server): Promise<VoiceMemoryNote[] | null> {
  let enabled: boolean;
  try { enabled = (await memorySettings(server)).enabled; }
  catch (error) {
    if ([401, 403, 404, 405].includes((error as { status?: number }).status ?? 0)) return null;
    throw error;
  }
  if (!enabled) return null;
  const places = await memoryPlaces(server);
  const count = (id: string) => places.layers.find(layer => layer.id === id)?.count ?? 0;
  const read = async (id: MemoryPlaceId, limit: number, line: Omit<VoiceMemoryNote, 'title'>) =>
    (await memoryPlace(server, id).list({ sort: 'recent', limit })).notes.map(note => ({ ...line, title: note.title }));
  const project = places.projects.find(p => p.count > 0);
  return (await Promise.all([
    count('pessoal') ? read('pessoal', 2, { place: 'pessoal' }) : [],
    project ? read(projectPlace(project.id), 1, { place: 'projeto', project: project.label }) : [],
    count('conhecimento') ? read('conhecimento', 1, { place: 'conhecimento' }) : [],
  ])).flat();
}

export interface LiveVoiceAudioSample { audioLevel?: number; totalAudioEnergy?: number; totalSamplesDuration?: number }
/** `null` não é silêncio: faltou medição ou ainda não há duas amostras para o delta. */
export function liveVoiceRms(sample: LiveVoiceAudioSample, previous?: LiveVoiceAudioSample): number | null {
  if (finite(sample.audioLevel) && sample.audioLevel >= 0 && sample.audioLevel <= 1) return sample.audioLevel;
  if (!previous || !finite(sample.totalAudioEnergy) || !finite(sample.totalSamplesDuration)
    || !finite(previous.totalAudioEnergy) || !finite(previous.totalSamplesDuration)) return null;
  const duration = sample.totalSamplesDuration - previous.totalSamplesDuration;
  const energy = sample.totalAudioEnergy - previous.totalAudioEnergy;
  if (duration <= 0 || energy < 0 || sample.totalAudioEnergy < 0 || sample.totalSamplesDuration < 0) return null;
  const rms = Math.sqrt(energy / duration);
  return Number.isFinite(rms) ? Math.min(1, rms) : null;
}
export function liveVoiceBarLevel(raw: number): number { return Math.round(Math.min(1, Math.max(0, raw) * 5) * 50) / 50; }

export type LiveVoiceSpeaker = 'you' | 'voice' | 'idle';
export type LiveVoiceStatus = 'connecting' | 'voice' | 'muted' | 'you' | 'thinking' | 'searching' | 'working' | 'listening';
export function liveVoiceSpeaker(input: number, output: number, muted: boolean): LiveVoiceSpeaker {
  const heard = muted ? 0 : input;
  if (heard > 0.08 && heard >= output) return 'you';
  if (output > 0.08 && output > heard) return 'voice';
  return 'idle';
}
export function liveVoiceStatus(live: boolean, who: LiveVoiceSpeaker, muted: boolean, activity: LiveVoiceActivity | null | undefined): LiveVoiceStatus {
  if (!live) return 'connecting';
  if (who === 'voice') return 'voice';
  if (muted) return 'muted';
  if (who === 'you') return 'you';
  return activity && activity !== 'idle' ? activity : 'listening';
}
/** Hora local HH:MM:SS de uma linha dos bastidores. */
export function liveVoiceClock(at: number): string {
  const d = new Date(at);
  return [d.getHours(), d.getMinutes(), d.getSeconds()].map(n => String(n).padStart(2, '0')).join(':');
}
/** Hora local HH:MM de uma ação feita. */
export const liveVoiceMinute = (at: number): string => liveVoiceClock(at).slice(0, 5);
/** Chave por tipo e hora de início: a linha mais velha que sai não troca a chave das outras. */
export function liveVoiceBackstageKeys(lines: readonly { kind: string | null; at?: number }[]): string[] {
  const seen = new Map<string, number>();
  return lines.map((line, i) => {
    if (line.at === undefined) return `i${i}`;
    const base = `${line.kind ?? '?'}-${line.at}`;
    const n = seen.get(base) ?? 0;
    seen.set(base, n + 1);
    return n ? `${base}-${n}` : base;
  });
}
export function liveVoiceThoughtTail(thought: string, lines = 3): string[] {
  return thought.split('\n').map(line => line.trim().replace(/^\*+|\*+$/g, '').trim()).filter(Boolean).slice(-lines);
}
