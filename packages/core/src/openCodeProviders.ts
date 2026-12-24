// Provedores do OpenCode: a lista e as formas de entrar são do serviço dele no servidor. A chave digitada vai direto
// para lá, e nenhuma resposta a traz de volta.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export type OpenCodeFieldValue = string | number | boolean;

export interface OpenCodeField {
  key: string;
  type: 'string' | 'number' | 'integer' | 'boolean' | 'external';
  title?: string;
  description?: string;
  required?: boolean;
  when?: { key: string; op: 'eq' | 'neq'; value: OpenCodeFieldValue }[];
  placeholder?: string;
  default?: OpenCodeFieldValue;
  options?: { value: string; label: string; description?: string }[];
  /** Com `options`: aceita também um valor fora da lista. */
  custom?: boolean;
  url?: string;
}

export interface OpenCodeMethod {
  type: 'key' | 'oauth' | 'external' | 'command';
  /** Ausente na chave: cada provedor tem no máximo uma. */
  id: string | null;
  label: string | null;
  fields: OpenCodeField[];
}

export interface OpenCodeConnection {
  /** `null` na variável de ambiente, que não se desconecta por aqui. */
  id: string | null;
  type: 'key' | 'oauth' | 'external' | 'env';
  label: string;
  /** O que o OpenCode diz quando a conta precisa de novo login. */
  problem: string | null;
}

export interface OpenCodeProvider {
  id: string;
  name: string;
  popular: boolean;
  methods: OpenCodeMethod[];
  connections: OpenCodeConnection[];
}

export interface OpenCodeProviders {
  installed: boolean;
  /** `false`: o serviço está parado e a lista traz só os conectados da última leitura. */
  running: boolean;
  providers: OpenCodeProvider[];
}

export type OpenCodeLogin = { done: true } | {
  done: false;
  kind: 'oauth' | 'command';
  attempt: string;
  url: string | null;
  instructions: string | null;
  /** A página mostra um código para colar aqui. */
  code: boolean;
  /** Sem a volta automática (navegador em outra máquina), o endereço final serve no lugar do código. */
  paste: boolean;
  notice: string | null;
};

export interface OpenCodeLoginStatus { status: 'pending' | 'complete' | 'failed' | 'expired'; message: string | null }

// O pedido pode ter de subir o serviço do OpenCode antes.
const WAIT = 60_000;
const enc = encodeURIComponent;
const send = <T>(server: Server, path: string, method: string, body?: unknown) =>
  apiFetchForServer<T>(server, `/api/opencode/${path}`, { method, ...(body === undefined ? {} : { body: JSON.stringify(body) }) }, WAIT);

/** `start` falso não sobe o serviço parado: serve para mostrar o que já está conectado. */
export function getOpenCodeProviders(server: Server, start: boolean, signal?: AbortSignal): Promise<OpenCodeProviders> {
  return apiFetchForServer(server, `/api/opencode/providers${start ? '' : '?start=0'}`, { signal }, WAIT);
}

export function connectOpenCodeKey(server: Server, provider: string,
  body: { key: string; answer?: Record<string, OpenCodeFieldValue>; replace?: string }): Promise<{ ok: true }> {
  return send(server, `providers/${enc(provider)}/key`, 'POST', body);
}

export function startOpenCodeLogin(server: Server, provider: string,
  body: { method: string; answer?: Record<string, OpenCodeFieldValue>; renew?: string }): Promise<OpenCodeLogin> {
  return send(server, `providers/${enc(provider)}/login`, 'POST', body);
}

const attemptPath = (provider: string, kind: string, attempt: string) => `providers/${enc(provider)}/login/${enc(kind)}/${enc(attempt)}`;

/** `renew`: a credencial que pediu novo login; terminado, o servidor tira a antiga se ela sobrou. */
export function getOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string, renew?: string): Promise<OpenCodeLoginStatus> {
  return send(server, `${attemptPath(provider, kind, attempt)}${renew ? `?renew=${enc(renew)}` : ''}`, 'GET');
}

export function finishOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string, code: string): Promise<{ ok: true }> {
  return send(server, `${attemptPath(provider, kind, attempt)}/code`, 'POST', { code });
}

export function cancelOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string): Promise<{ ok: true }> {
  return send(server, attemptPath(provider, kind, attempt), 'DELETE');
}

export function disconnectOpenCode(server: Server, credential: string): Promise<{ ok: true }> {
  return send(server, `credentials/${enc(credential)}`, 'DELETE');
}

/** Conectados, populares e o resto, já com a busca; o provedor conectado que aceita outra conta aparece só em cima. */
export function groupOpenCodeProviders(list: readonly OpenCodeProvider[], term: string) {
  const wanted = term.trim().toLowerCase();
  const found = wanted ? list.filter((one) => one.name.toLowerCase().includes(wanted) || one.id.toLowerCase().includes(wanted)) : list;
  const connected = found.filter((one) => one.connections.length > 0);
  const free = found.filter((one) => one.connections.length === 0);
  return { connected, popular: free.filter((one) => one.popular), rest: free.filter((one) => !one.popular) };
}

export type OpenCodeAnswers = Record<string, OpenCodeFieldValue | undefined>;

/** O valor que vale para o campo: o digitado, senão o padrão do provedor. */
const valueOf = (field: OpenCodeField, typed: OpenCodeAnswers) => typed[field.key] ?? field.default;

/** Os campos que se aplicam ao que já foi respondido. */
export function openCodeFields(fields: readonly OpenCodeField[], typed: OpenCodeAnswers): OpenCodeField[] {
  const at = (key: string) => { const field = fields.find((one) => one.key === key); return field ? valueOf(field, typed) : undefined; };
  return fields.filter((field) => (field.when ?? []).every((rule) => (at(rule.key) === rule.value) === (rule.op === 'eq')));
}

/** As respostas para o envio, ou o campo obrigatório que falta. */
export function openCodeAnswer(fields: readonly OpenCodeField[], typed: OpenCodeAnswers): { answer: Record<string, OpenCodeFieldValue> } | { missing: OpenCodeField } {
  const answer: Record<string, OpenCodeFieldValue> = {};
  for (const field of openCodeFields(fields, typed)) {
    if (field.type === 'external') continue;
    const raw = valueOf(field, typed);
    const text = typeof raw === 'string' ? raw.trim() : raw;
    const numeric = field.type === 'number' || field.type === 'integer';
    const value = numeric && typeof text === 'string' && text ? Number(text) : text;
    if (value === undefined || value === '' || (typeof value === 'number' && !Number.isFinite(value))) {
      if (field.required || (value !== undefined && value !== '')) return { missing: field };
      continue;
    }
    answer[field.key] = value;
  }
  return { answer };
}
