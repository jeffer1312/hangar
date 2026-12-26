// Modelos que cada conta dos agentes oferece: a lista do `@` no campo de mensagem e a referência que vai no texto.
import { fold } from './accountsList';
import { apiFetchForServer } from './api';
import type { ContextRef, ModelRef } from './contextRefs';
import { providerName } from './format';
import type { ModelOffer } from './openCodeOffers';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';
import type { SessionInfo } from './types';

export interface AgentModel { id: string; name: string; efforts?: string[]; offer?: ModelOffer }

export interface AgentAccount {
  provider: string;
  /** Valor de `conta` ou `codex_account` na abertura; nulo em Kimi, Pi, omp e OpenCode. */
  account: string | null;
  label: string;
  credential?: string | null;
  used_pct?: number | null;
  models: AgentModel[];
}

export interface AgentPending { provider: string; label: string; code?: string }

export interface AgentModels { agents: AgentAccount[]; loading: AgentPending[]; failed: AgentPending[] }

/** `GET /api/agent-models`; `null` em servidor sem a rota. `waitMs` espera a primeira leitura de cada conta. */
export async function getAgentModels(server: Server, waitMs = 0): Promise<AgentModels | null> {
  try {
    return await apiFetchForServer<AgentModels>(server, `/api/agent-models?wait_ms=${waitMs}`, undefined, waitMs + 15_000, true);
  } catch (e) {
    if (isMissingRoute(e)) return null;
    throw e;
  }
}

/** Uma linha do `@`: o agente e a conta; sem `account`, o servidor escolhe (`auto`) ou o agente não tem conta. */
export interface ModelMention {
  provider: string;
  model: string;
  name: string;
  account: string | null;
  accountLabel: string;
  usedPct: number | null;
  /** "Automática": só quando o agente tem mais de uma conta com o modelo. */
  auto: boolean;
}

export interface ModelMentionGroup { name: string; rows: ModelMention[] }

/** Letras digitadas antes de a lista de modelos abrir: só `@` continua sendo das sessões e dos arquivos. */
export const MODEL_QUERY_MIN = 2;
/** A lista rola; o teto só evita desenhar o catálogo inteiro de um provedor com centenas de modelos. */
const MODEL_GROUPS_MAX = 40;

// Os objetos são os mesmos entre as teclas: cada modelo é normalizado uma vez.
const normalized = new WeakMap<AgentModel, { key: string; hay: string }>();

function foldedModel(model: AgentModel, provider: string): { key: string; hay: string } {
  let known = normalized.get(model);
  if (!known) {
    known = { key: fold(model.name), hay: fold(`${model.name} ${model.id} ${provider} ${providerName(provider as SessionInfo['provider'])} ${model.offer?.provider_name ?? ''}`) };
    normalized.set(model, known);
  }
  return known;
}

/** As linhas do `@`, agrupadas pelo nome do modelo; o nome que começa pelo que foi digitado vem antes. `unread` são as
 *  contas ainda sem lista: contam para saber se o agente tem uma conta só. */
export function modelMentionGroups(agents: readonly AgentAccount[], query: string, unread: readonly AgentPending[] = []): ModelMentionGroup[] {
  // O texto de busca casa por pedaços: `opus 5` e `gpt-6` acham o nome com espaço ou hífen.
  const needle = fold(query.trim()).split(/[\s-]+/).filter(Boolean);
  if (needle.join('').length < MODEL_QUERY_MIN) return [];
  // Por nome e, dentro dele, por agente e modelo: as contas da mesma escolha ficam juntas.
  const groups = new Map<string, { name: string; choices: Map<string, ModelMention[]> }>();
  const accounts = new Map<string, number>();
  for (const { provider, account, label, used_pct, models } of agents) {
    accounts.set(provider, (accounts.get(provider) ?? 0) + 1);
    for (const model of models) {
      const { key, hay } = foldedModel(model, provider);
      if (!needle.every((part) => hay.includes(part))) continue;
      const group = groups.get(key) ?? { name: model.name, choices: new Map<string, ModelMention[]>() };
      groups.set(key, group);
      const choice = `${provider}\n${model.id}`;
      const rows = group.choices.get(choice) ?? [];
      group.choices.set(choice, rows);
      rows.push({ provider, model: model.id, name: model.name, account, accountLabel: label, usedPct: used_pct ?? null, auto: false });
    }
  }
  for (const { provider, label } of unread) {
    if (!agents.some((agent) => agent.provider === provider && agent.label === label)) accounts.set(provider, (accounts.get(provider) ?? 0) + 1);
  }
  const rank = (key: string) => (key.startsWith(needle[0]) ? 0 : 1);
  return [...groups]
    .sort(([a], [b]) => rank(a) - rank(b))
    .slice(0, MODEL_GROUPS_MAX)
    .map(([, { name, choices }]) => ({ name, rows: [...choices.values()].flatMap((rows) => accountRows(rows, accounts.get(rows[0].provider) === 1)) }));
}

/** Mais de uma conta com o modelo: a "Automática" e cada conta. A conta única do agente não mostra o nome, e a escolha fica
 *  com o servidor; a única que tem o modelo mostra, porque o servidor poderia escolher outra. */
function accountRows(rows: ModelMention[], onlyAccount: boolean): ModelMention[] {
  if (rows[0].account === null) return rows;
  const unnamed = { ...rows[0], account: null, accountLabel: '' };
  if (rows.length > 1) return [{ ...unnamed, usedPct: null, auto: true }, ...rows];
  return onlyAccount ? [unnamed] : rows;
}

/** O nome que entra no texto: o que a mesma escolha já tem na bandeja, senão o mais curto que nenhuma outra usa. O nativo
 *  segue a mesma ordem: mudou aqui, muda lá. */
export function modelTokenFor(choice: ModelMention, held: readonly ContextRef[]): string {
  const models = held.filter((ref): ref is ModelRef => ref.kind === 'model' && ref.token !== '');
  const same = models.find((ref) => ref.provider === choice.provider && ref.model === choice.model && ref.account === (choice.account ?? ''));
  if (same) return same.token;
  const taken = new Set(models.map((ref) => ref.token));
  const agent = providerName(choice.provider as SessionInfo['provider']);
  const place = choice.accountLabel || agent;
  const full = `${choice.name} (${agent}, ${place})`;
  const free = [choice.name, `${choice.name} (${place})`, full].find((token) => !taken.has(token));
  if (free) return free;
  let n = 2;
  while (taken.has(`${full} ${n}`)) n += 1;
  return `${full} ${n}`;
}

export function modelRefFrom(choice: ModelMention, held: readonly ContextRef[]): ModelRef {
  return {
    kind: 'model', provider: choice.provider, model: choice.model, label: choice.name,
    account: choice.account ?? '', accountLabel: choice.accountLabel, token: modelTokenFor(choice, held), comment: '',
  };
}
