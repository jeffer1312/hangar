// Provedores do OpenCode: a lista e as formas de entrar são do serviço dele no servidor. A chave digitada vai direto
// para lá, e nenhuma resposta a traz de volta.
import { fold } from './accountsList';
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
  /** Não se desenha: só o padrão dele vai no envio. */
  hidden?: boolean;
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
  /** Onde resolver o problema sem entrar de novo: a credencial continua valendo. */
  problem_url?: string | null;
  /** Nome do login que outros provedores e servidores MCP também usam: desconectar tira todos. */
  shared?: string | null;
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
  apiFetchForServer<T>(server, path, { method, ...(body === undefined ? {} : { body: JSON.stringify(body) }) }, WAIT);

/** `start` falso traz só os conectados e não sobe o serviço parado. */
export function getOpenCodeProviders(server: Server, start: boolean): Promise<OpenCodeProviders> {
  return send(server, `/api/opencode/providers${start ? '' : '?start=0'}`, 'GET');
}

export function connectOpenCodeKey(server: Server, provider: string,
  body: { key: string; answer?: Record<string, OpenCodeFieldValue>; replace?: string }): Promise<{ ok: true }> {
  return send(server, `/api/opencode/providers/${enc(provider)}/key`, 'POST', body);
}

export function startOpenCodeLogin(server: Server, provider: string,
  body: { method: string; answer?: Record<string, OpenCodeFieldValue> }): Promise<OpenCodeLogin> {
  return send(server, `/api/opencode/providers/${enc(provider)}/login`, 'POST', body);
}

const attemptPath = (provider: string, kind: string, attempt: string) => `/api/opencode/providers/${enc(provider)}/login/${enc(kind)}/${enc(attempt)}`;

export function getOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string): Promise<OpenCodeLoginStatus> {
  return send(server, attemptPath(provider, kind, attempt), 'GET');
}

export function finishOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string, code: string): Promise<{ ok: true }> {
  return send(server, `${attemptPath(provider, kind, attempt)}/code`, 'POST', { code });
}

export function cancelOpenCodeLogin(server: Server, provider: string, kind: string, attempt: string): Promise<{ ok: true }> {
  return send(server, attemptPath(provider, kind, attempt), 'DELETE');
}

export function disconnectOpenCode(server: Server, credential: string): Promise<{ ok: true }> {
  return send(server, `/api/opencode/credentials/${enc(credential)}`, 'DELETE');
}

/** Conectados, populares e o resto, já com a busca; o provedor conectado que aceita outra conta aparece só em cima. */
export function groupOpenCodeProviders(list: readonly OpenCodeProvider[], term: string) {
  const wanted = fold(term.trim());
  const found = list.filter((one) => fold(one.name).includes(wanted) || fold(one.id).includes(wanted));
  const connected = found.filter((one) => one.connections.length > 0);
  const free = found.filter((one) => one.connections.length === 0);
  return { connected, popular: free.filter((one) => one.popular), rest: free.filter((one) => !one.popular) };
}

export type OpenCodeAnswers = Record<string, OpenCodeFieldValue | undefined>;

const numeric = (field: OpenCodeField) => field.type === 'number' || field.type === 'integer';

/** O que foi digitado no campo. O nome dele vem do provedor e pode ser igual a algo que todo objeto já tem. */
export const openCodeTyped = (field: OpenCodeField, typed: OpenCodeAnswers) => Object.hasOwn(typed, field.key) ? typed[field.key] : undefined;

/** O valor que vale para o campo, no tipo dele: o digitado, senão o padrão. Número que não se lê segue como texto. */
function valueOf(field: OpenCodeField, typed: OpenCodeAnswers): OpenCodeFieldValue | undefined {
  // O interruptor desligado já é uma resposta.
  const raw = openCodeTyped(field, typed) ?? field.default ?? (field.type === 'boolean' && field.required ? false : undefined);
  if (typeof raw !== 'string') return raw;
  const text = raw.trim();
  const number = numeric(field) && text ? Number(text) : NaN;
  return (field.type === 'integer' ? Number.isInteger(number) : Number.isFinite(number)) ? number : text;
}

/** Os campos que se aplicam ao que já foi respondido, com a regra do OpenCode: sem resposta, ou escondido por outra
 *  condição, o campo de que este depende não satisfaz nenhuma das duas operações. */
export function openCodeFields(fields: readonly OpenCodeField[], typed: OpenCodeAnswers): OpenCodeField[] {
  const answered = new Map<string, OpenCodeFieldValue>();
  return fields.filter((field) => {
    const applies = (field.when ?? []).every((rule) => answered.has(rule.key) && (answered.get(rule.key) === rule.value) === (rule.op === 'eq'));
    const value = applies ? valueOf(field, typed) : undefined;
    if (value !== undefined && value !== '') answered.set(field.key, value);
    return applies;
  });
}

/** O login sem campo para desenhar começa direto, com o padrão dos escondidos. */
export const openCodeNeedsForm = (method: OpenCodeMethod) => method.type === 'key' || method.fields.some((field) => !field.hidden);

/** Só com a variável de ambiente do servidor ainda dá para ligar uma chave ou um login. */
export const canConnectOpenCode = (provider: OpenCodeProvider) =>
  provider.methods.length > 0 && provider.connections.every((one) => one.type === 'env');

/** As respostas para o envio, ou o campo obrigatório que falta. */
export function openCodeAnswer(fields: readonly OpenCodeField[], typed: OpenCodeAnswers): { answer: Record<string, OpenCodeFieldValue> } | { missing: OpenCodeField } {
  const answer: [string, OpenCodeFieldValue][] = [];
  for (const field of openCodeFields(fields, typed)) {
    if (field.type === 'external') {
      if (openCodeTyped(field, typed) !== true) return { missing: field };
      answer.push([field.key, true]);
      continue;
    }
    const value = valueOf(field, typed);
    if (value === undefined || value === '') {
      if (field.required) return { missing: field };
      continue;
    }
    if (numeric(field) && typeof value === 'string') return { missing: field };
    answer.push([field.key, value]);
  }
  return { answer: Object.fromEntries(answer) };
}
