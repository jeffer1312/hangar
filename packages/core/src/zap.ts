// Contrato do número de agente do WhatsApp (o zap): espelha `crates/hangar-zap/src/http.rs` e, do lado do Assistente,
// `WhatsappOverview`/`WatchedContact` de `crates/hangar-api/src/assistant.rs` (nomes e valores do serde).
import { apiFetchForServer } from './api';
import { providerName } from './format';
import * as m from './paraglide/messages';
import type { Server } from './servers';

export type ZapService = 'running' | 'stopped' | 'absent';
export type ZapStep = 'download' | 'account' | 'service' | 'start';
/** As tarefas que a tela acompanha; `auto_update` é a passada do relógio do servidor, que não troca a tela. */
export type ZapJobKind = 'install' | 'account' | 'update' | 'auto_update';
/** `{kind,step,done,error,outcome}` do `hangar-managed-binary`; `error.detail` é texto do servidor. */
export interface ZapJob {
  kind: ZapJobKind | string; step: ZapStep | string; done: boolean;
  error: { code: string; detail: string } | null; outcome: string | null;
}
/** Código para digitar no celular do agente; `valid_until` em segundos Unix. */
export interface ZapPairingCode { code: string; phone: string; valid_until: number }
/** O pareamento em curso; `error` vazio é sem erro. */
export interface ZapPairing {
  qr_svg: string | null; qr_expired: boolean; code: ZapPairingCode | null; confirmed: boolean; disconnected: boolean; error: string;
}
/** A ligação do número de agente no ar; `name` fica vazio até o zap achar o contato. `started_at` em RFC 3339, UTC. */
export interface ZapCall { id: string; contact: string; name: string; started_at: string; voice: 'gemini' | 'codex'; mode: 'owner' | 'message' }
/** `GET /api/zap`. `number`: só algarismos, com o DDI. `reachable: false` com o serviço `running`: o zap aceita a conexão e
 *  não responde; sem conta (ou servidor sem o campo), não vem. `call`: servidor anterior à ligação na tela não manda. */
export interface ZapState {
  supported: boolean; unsupported_reason: 'platform' | 'glibc_too_old' | null;
  installed: boolean; accepted_at: string | null; paused: boolean; assistant_elsewhere: boolean;
  installed_tag: string | null; version: string | null; account: string | null; service: ZapService; reachable?: boolean | null;
  connected: boolean; number: string | null; pairing: ZapPairing | null; job: ZapJob | null;
  update: { latest: string; checked_at: string } | null; call?: ZapCall | null;
}
/** `GET/PUT /api/zap/allowed`, em JIDs completos; na leitura `allowed` já traz o dono. */
export interface ZapAllowed { owner: string; allowed: string[]; groups: string[] }
/** `confirmed: false`: a sessão daqui saiu, mas o WhatsApp não confirmou; o aparelho pode seguir na lista do celular. */
export interface ZapDisconnect { ok: boolean; confirmed: boolean; warning?: string }

export type WhatsappNumber = 'agent' | 'personal';
/** `reply` só no número de agente: o servidor recusa no pessoal. */
export type WatchMode = 'notify' | 'draft' | 'reply';
export interface WatchedContact { number: WhatsappNumber; jid: string; name: string; mode: WatchMode }
export interface IgnoredContact { jid: string; name: string; at: string }
/** `GET /api/assistant/whatsapp`: os números da semana do número de agente, os vigiados dos dois números e os recusados. */
export interface WhatsappOverview {
  requests_week: number; text_decisions_week: number; calls_week: number;
  watched_contacts: WatchedContact[]; ignored: IgnoredContact[];
}
/** Um contato ou grupo do número de agente (`GET /api/zap/chats`): `jid` como a lista de quem pode falar guarda; `number`,
 *  só os algarismos, vazio no grupo; `participants` só no grupo de tamanho conhecido. */
export interface ZapChat { jid: string; name: string; number: string; group: boolean; participants?: number }
/** Uma conversa do número pessoal (`GET /api/whatsapp/chats`); `chat` é o JID. */
export interface WhatsAppChat { chat: string; name: string; is_group: boolean; messages?: number; last_at?: string }

/** `hangar_api::assistant::WATCHED_CONTACTS_MAX`, por número. */
export const WATCHED_CONTACTS_MAX = 10;
/** A tela relê o estado neste ritmo enquanto instala ou pareia: o QR troca sozinho no zap. */
export const ZAP_POLL_MS = 1_000;
/** Com o número conectado, a tela relê neste ritmo para ver a ligação que começa ou acaba. */
export const ZAP_CALL_WATCH_MS = 3_000;

const json = (method: string, body?: unknown): RequestInit => ({ method, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });

/** O servidor espera até 3 s o zap duas vezes. */
export const getZap = (s: Server) => apiFetchForServer<ZapState>(s, '/api/zap', undefined, 15_000);
/** Sem o aceite o servidor recusa (`zap_accept_required`); outra tarefa em curso é `zap_busy`. */
export const installZap = (s: Server) => apiFetchForServer<{ job: ZapJob }>(s, '/api/zap/install', json('POST', { accept: true }));
/** `owner`: o número do dono, só algarismos com o DDI. */
export const createZapAccount = (s: Server, owner: string) =>
  apiFetchForServer<{ job: ZapJob }>(s, '/api/zap/account', json('POST', { owner }));
/** O QR chega no estado (`pairing.qr_svg`). */
export const pairZapQr = (s: Server) => apiFetchForServer<unknown>(s, '/api/zap/pair', json('POST', { method: 'qr' }), 30_000);
export const pairZapCode = (s: Server, phone: string) =>
  apiFetchForServer<ZapPairingCode>(s, '/api/zap/pair', json('POST', { method: 'code', phone }), 30_000);
export const updateZap = (s: Server) => apiFetchForServer<{ job: ZapJob }>(s, '/api/zap/update', json('POST'));
/** Parar e religar esperam o serviço: o prazo padrão cortaria a resposta de um pedido que deu certo. */
export const pauseZap = (s: Server) => apiFetchForServer<{ ok: boolean }>(s, '/api/zap/pause', json('POST'), 90_000);
export const resumeZap = (s: Server) => apiFetchForServer<{ ok: boolean }>(s, '/api/zap/resume', json('POST'), 90_000);
/** A recusa do zap é 409 `zap_disconnect_refused` com a frase dele em `detail.msg`. */
export const disconnectZap = (s: Server) => apiFetchForServer<ZapDisconnect>(s, '/api/zap/disconnect', json('POST'), 45_000);
/** Sem ligação em curso é 409 `zap_no_call`. */
/** Desliga a ligação `id` que a tela mostra; outra no lugar dela é 409 `zap_no_call`. */
export const hangUpZapCall = (s: Server, id: string) => apiFetchForServer<{ ok: boolean }>(s, '/api/zap/call/hangup', json('POST', { id }));
export const uninstallZap = (s: Server) => apiFetchForServer<{ ok: boolean }>(s, '/api/zap/uninstall', json('POST'), 90_000);
export const getZapAllowed = (s: Server) => apiFetchForServer<ZapAllowed>(s, '/api/zap/allowed');
/** Os contatos e grupos do número de agente cujo nome tem `q` (ou o número, a partir de três algarismos), até 50; sem `q`, os
 *  mais recentes. O servidor pergunta ao zap: zap parado é 409 `zap_off`. */
export function getZapChats(s: Server, q = ''): Promise<{ chats: ZapChat[] }> {
  const query = q.trim() ? `?${new URLSearchParams({ q: q.trim() }).toString()}` : '';
  return apiFetchForServer(s, `/api/zap/chats${query}`);
}
export const putZapAllowed = (s: Server, allowed: ZapAllowed) =>
  apiFetchForServer<ZapAllowed>(s, '/api/zap/allowed', json('PUT', zapAllowedBody(allowed)));

export const getAssistantWhatsapp = (s: Server) => apiFetchForServer<WhatsappOverview>(s, '/api/assistant/whatsapp');
/** Troca a lista inteira de vigiados de `number`; a do outro número fica como está. */
export const putAssistantWatched = (s: Server, number: WhatsappNumber, contacts: readonly WatchedContact[]) =>
  apiFetchForServer<WhatsappOverview>(s, '/api/assistant/whatsapp/watched', json('PUT', {
    number, contacts: contacts.map(({ jid, name, mode }) => ({ number, jid, name, mode })),
  }));
/** A pessoa recusada volta a virar pergunta na próxima mensagem. */
export const unignoreAssistantContact = (s: Server, jid: string) =>
  apiFetchForServer<WhatsappOverview>(s, '/api/assistant/whatsapp/unignore', json('POST', { jid }));
/** As conversas do número pessoal, para escolher quem vigiar. */
export function getPersonalChats(s: Server, q = '', limit = 30): Promise<{ chats: WhatsAppChat[] }> {
  const query = new URLSearchParams({ limit: String(limit) });
  if (q.trim()) query.set('q', q.trim());
  return apiFetchForServer(s, `/api/whatsapp/chats?${query.toString()}`);
}

/** O que a página do número de agente mostra, decidido só pelo `GET /api/zap`. */
export type ZapView = 'unsupported' | 'elsewhere' | 'working' | 'not_installed' | 'no_account' | 'paused' | 'unreachable' | 'pairing' | 'connected';

/** Tarefa do dono ainda andando; a do relógio não prende a tela. */
export const zapJobRunning = (state: Pick<ZapState, 'job'>): boolean =>
  !!state.job && !state.job.done && state.job.kind !== 'auto_update';

export function zapView(state: ZapState): ZapView {
  if (!state.supported) return 'unsupported';
  // Fora da máquina do Assistente nada se instala nem se pareia: sobra só remover o que ficou.
  if (state.assistant_elsewhere) return 'elsewhere';
  if (zapJobRunning(state)) return 'working';
  if (!state.installed) return 'not_installed';
  if (!state.account) return 'no_account';
  if (state.paused) return 'paused';
  if (state.service !== 'running' || state.reachable === false) return 'unreachable';
  return state.connected ? 'connected' : 'pairing';
}

/** As etapas da tarefa, na ordem em que o servidor as anda. */
export const zapSteps = (kind: string): readonly ZapStep[] =>
  (kind === 'account' ? ['account', 'service', 'start'] : ['download', 'service', 'start']);

/** A etapa da tarefa na lista; etapa que a lista não tem conta como a primeira. */
export function zapStepIndex(job: Pick<ZapJob, 'kind' | 'step'>): number {
  return Math.max(0, zapSteps(job.kind).indexOf(job.step as ZapStep));
}

/** A tarefa do dono que terminou com falha, para a faixa de erro com o Tentar de novo. */
export function zapFailedJob(state: Pick<ZapState, 'job'>): { kind: 'install' | 'account' | 'update'; code: string; detail: string } | null {
  const job = state.job;
  if (!job?.done || !job.error) return null;
  const kind = (['install', 'account', 'update'] as const).find((k) => k === job.kind);
  return kind ? { kind, code: job.error.code, detail: job.error.detail } : null;
}

/** Minutos que o código de pareamento ainda vale, arredondado para cima; vencido é 0. */
export const zapCodeMinutesLeft = (code: Pick<ZapPairingCode, 'valid_until'>, nowMs: number): number =>
  Math.max(0, Math.ceil((code.valid_until * 1000 - nowMs) / 60_000));

/** Só os algarismos do que a pessoa digitou ("+55 (21) 99123-4567" vira "5521991234567"). */
export const zapPhoneDigits = (text: string): string => text.replace(/\D/g, '');
/** O que a pessoa digitou é um número com DDI e DDD. O do Brasil sem o 55 é recusado: ele chegaria ao WhatsApp como o de
 *  outro país. O `+` na frente diz que o DDI está ali. */
export const zapPhoneValid = (typed: string): boolean => /^\d{10,15}$/.test(zapPhoneDigits(typed)) && !zapCountryMissing(typed);
/** Um número do Brasil digitado sem o 55: DDD e celular com o nono dígito, ou dez algarismos. */
const zapCountryMissing = (typed: string): boolean =>
  !typed.trimStart().startsWith('+') && /^(\d{10}|\d[1-9]9\d{8})$/.test(zapPhoneDigits(typed));
/** O motivo de recusar o número digitado; vazio aceita. */
export const zapPhoneError = (typed: string): string =>
  (zapPhoneValid(typed) ? '' : zapCountryMissing(typed) ? m.whatsapp_phone_country_missing() : m.native_whatsapp_pair_phone_invalid());
export const phoneJid = (digits: string): string => `${digits}@s.whatsapp.net`;
export const isGroupJid = (jid: string): boolean => jid.endsWith('@g.us');
/** Os algarismos de um JID de telefone, sem o aparelho; vazio para grupo ou JID sem número. */
export function jidDigits(jid: string): string {
  const user = jid.split('@')[0]?.split(':')[0] ?? '';
  return !isGroupJid(jid) && /^\d+$/.test(user) ? user : '';
}

const brazil = (digits: string) => digits.startsWith('55') && (digits.length === 12 || digits.length === 13);

/** "+55 21 99123-4567"; fora do Brasil, "+" e os algarismos. */
export function formatPhone(digits: string): string {
  if (!brazil(digits)) return `+${digits}`;
  const local = digits.slice(4);
  return `+55 ${digits.slice(2, 4)} ${local.slice(0, local.length - 4)}-${local.slice(-4)}`;
}

/** Segundos de ligação até `nowMs`; data que não se lê, ou adiante do relógio, é 0. */
export function zapCallSeconds(startedAt: string, nowMs: number): number {
  const start = Date.parse(startedAt);
  return Number.isNaN(start) ? 0 : Math.max(0, Math.floor((nowMs - start) / 1000));
}

/** "02:13"; de uma hora em diante, "1:02:05". */
export function zapCallClock(secs: number): string {
  const two = (n: number) => String(n).padStart(2, '0');
  const hours = Math.floor(secs / 3600);
  const rest = `${two(Math.floor((secs % 3600) / 60))}:${two(secs % 60)}`;
  return hours ? `${hours}:${rest}` : rest;
}

/** As duas linhas da faixa da ligação no ar; sem o nome do contato, o telefone (ou o que vem antes do "@"). */
export function zapCallStrip(call: ZapCall, nowMs: number): { title: string; detail: string } {
  const user = call.contact.split('@')[0] ?? '';
  const name = call.name.trim() || (/^\d+$/.test(user) ? formatPhone(user) : user);
  return {
    title: m.whatsapp_agent_call_live({ name }),
    detail: m.whatsapp_agent_call_live_detail({
      time: zapCallClock(zapCallSeconds(call.started_at, nowMs)),
      voice: call.voice === 'codex' ? providerName('codex') : m.whatsapp_agent_call_gemini(),
      mode: call.mode === 'owner' ? m.whatsapp_agent_call_live_owner() : m.whatsapp_agent_call_live_message(),
    }),
  };
}

/** "12 pessoas" de um grupo; `null` sem o tamanho, para a tela não mostrar "0 pessoas". */
export function zapGroupPeople(participants: number | undefined): string | null {
  if (!participants || participants < 1) return null;
  return participants === 1 ? m.whatsapp_contact_people_one() : m.whatsapp_contact_people({ n: participants });
}

/** O número com o meio escondido, como o pessoal aparece ("+55 21 9876••4321"). */
export function maskPhone(digits: string): string {
  if (digits.length < 8) return `+${digits}`;
  if (!brazil(digits)) return `+${digits.slice(0, digits.length - 5)}••${digits.slice(-4)}`;
  const local = digits.slice(4);
  return `+55 ${digits.slice(2, 4)} ${local.slice(0, local.length - 5)}••${local.slice(-4)}`;
}

/** O que cada número faz com um vigiado: o pessoal não responde sozinho. */
export const watchModes = (number: WhatsappNumber): readonly WatchMode[] =>
  (number === 'agent' ? ['notify', 'draft', 'reply'] : ['notify', 'draft']);

export const watchedOf = (all: readonly WatchedContact[], number: WhatsappNumber): WatchedContact[] =>
  all.filter((c) => c.number === number);

/** A lista de `number` com o contato no fim, em "Só avisar"; `null` se ele já está nela ou ela já está cheia. */
export function addWatched(all: readonly WatchedContact[], number: WhatsappNumber, contact: { jid: string; name: string }): WatchedContact[] | null {
  const mine = watchedOf(all, number);
  if (mine.length >= WATCHED_CONTACTS_MAX || mine.some((c) => c.jid === contact.jid)) return null;
  return [...mine, { number, jid: contact.jid, name: contact.name, mode: 'notify' }];
}

export function setWatchedMode(all: readonly WatchedContact[], number: WhatsappNumber, jid: string, mode: WatchMode): WatchedContact[] {
  return watchedOf(all, number).map((c) => (c.jid === jid ? { ...c, mode } : c));
}

export const removeWatched = (all: readonly WatchedContact[], number: WhatsappNumber, jid: string): WatchedContact[] =>
  watchedOf(all, number).filter((c) => c.jid !== jid);

/** A lista inteira com a de `number` trocada por `mine`, na ordem do servidor: a tela mostra antes de a gravação voltar. */
export const withWatched = (all: readonly WatchedContact[], number: WhatsappNumber, mine: readonly WatchedContact[]): WatchedContact[] =>
  [...all.filter((c) => c.number !== number), ...mine];

/** Quem a lista libera, sem o dono: ele sempre fala e não sai da lista. */
export const zapAllowedPeople = (a: ZapAllowed): string[] => a.allowed.filter((jid) => jid !== a.owner);

/** O corpo do `PUT`: o dono fora de `allowed` e sem repetidos. */
export function zapAllowedBody(a: ZapAllowed): ZapAllowed {
  return { owner: a.owner, allowed: [...new Set(zapAllowedPeople(a))], groups: [...new Set(a.groups)] };
}

/** A lista com mais uma conversa (grupo em `groups`); `null` se ela já pode falar. */
export function addZapAllowed(a: ZapAllowed, jid: string): ZapAllowed | null {
  if (jid === a.owner || a.allowed.includes(jid) || a.groups.includes(jid)) return null;
  return isGroupJid(jid) ? { ...a, groups: [...a.groups, jid] } : { ...a, allowed: [...a.allowed, jid] };
}

/** O WhatsApp registra as contas antigas do Brasil sem o nono dígito, e a pessoa digita com. */
const samePhone = (a: string, b: string): boolean => {
  const plain = (number: string) => number.replace(/^(55\d\d)9([6-9]\d{7})$/, '$1$2');
  return a !== '' && plain(a) === plain(b);
};

/** A lista com `jid` de dono; o dono de antes sai dela. */
export const changeZapOwner = (a: ZapAllowed, jid: string): ZapAllowed => ({
  ...a, owner: jid, allowed: a.allowed.filter((j) => !samePhone(jidDigits(j), jidDigits(a.owner)) && !samePhone(jidDigits(j), jidDigits(jid))),
});

/** Por que `jid` não pode virar o dono: já é ele, ou é o próprio número de agente (`agent`, só algarismos). O dono gravado com
 *  o nono dígito trocado se corrige aqui: o WhatsApp compara o número inteiro. */
export function zapOwnerRefusal(a: ZapAllowed, agent: string | null, jid: string): 'already' | 'agent' | null {
  if (jidDigits(jid) === jidDigits(a.owner)) return 'already';
  return samePhone(jidDigits(jid), agent ?? '') ? 'agent' : null;
}

export const removeZapAllowed = (a: ZapAllowed, jid: string): ZapAllowed =>
  ({ ...a, allowed: a.allowed.filter((j) => j === a.owner || j !== jid), groups: a.groups.filter((j) => j !== jid) });
