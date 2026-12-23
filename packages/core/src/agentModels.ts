// Modelos que cada conta dos agentes oferece: a lista do `@` no campo de mensagem e a referência que vai no texto.
import { apiFetchForServer } from './api';
import type { ContextRef, ModelRef } from './contextRefs';
import { providerName } from './format';
import { isMissingRoute } from './pluginUi';
import type { Server } from './servers';
import type { SessionInfo } from './types';

export interface AgentModel { id: string; name: string; efforts?: string[] }

export interface AgentAccount {
  provider: string;
  /** Valor de `conta` ou `codex_account` na abertura; nulo em Kimi, Pi e omp. */
  account: string | null;
  label: string;
  default: boolean;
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
const MODEL_GROUPS_MAX = 6;

const fold = (value: string) => value.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();

/** O texto de busca casa por pedaços: `opus 5` e `gpt-6` acham o nome com espaço ou hífen. */
function matches(needle: string[], model: AgentModel, provider: string): boolean {
  const hay = fold(`${model.name} ${model.id} ${provider} ${providerName(provider as SessionInfo['provider'])}`);
  return needle.every((part) => hay.includes(part));
}

/** As linhas do `@`, agrupadas pelo nome do modelo; o nome que começa pelo que foi digitado vem antes. */
export function modelMentionGroups(agents: readonly AgentAccount[], query: string): ModelMentionGroup[] {
  const needle = fold(query.trim()).split(/[\s-]+/).filter(Boolean);
  if (needle.join('').length < MODEL_QUERY_MIN) return [];
  const groups = new Map<string, { group: ModelMentionGroup; at: number }>();
  for (const agent of agents) {
    for (const model of agent.models) {
      if (!matches(needle, model, agent.provider)) continue;
      const key = fold(model.name);
      const entry = groups.get(key) ?? { group: { name: model.name, rows: [] }, at: groups.size };
      groups.set(key, entry);
      const own = { provider: agent.provider, model: model.id, name: model.name };
      const last = entry.group.rows.findIndex((row) => row.provider === agent.provider && row.model === model.id && !row.auto);
      // A segunda conta do mesmo agente traz a "Automática", antes das duas.
      if (last >= 0 && agent.account !== null && !entry.group.rows.some((row) => row.auto && row.provider === agent.provider && row.model === model.id)) {
        entry.group.rows.splice(last, 0, { ...own, account: null, accountLabel: '', usedPct: null, auto: true });
      }
      entry.group.rows.push({ ...own, account: agent.account, accountLabel: agent.label, usedPct: agent.used_pct ?? null, auto: false });
    }
  }
  const rank = (name: string) => (fold(name).startsWith(needle[0]) ? 0 : 1);
  return [...groups.values()]
    .sort((a, b) => rank(a.group.name) - rank(b.group.name) || a.at - b.at)
    .slice(0, MODEL_GROUPS_MAX)
    .map(({ group }) => ({ ...group, rows: soleAccount(group.rows) }));
}

/** Agente de uma conta só não mostra o nome dela, e a escolha fica com o servidor. */
function soleAccount(rows: ModelMention[]): ModelMention[] {
  return rows.map((row) => {
    const same = rows.filter((other) => other.provider === row.provider && other.model === row.model && !other.auto);
    return row.auto || row.account === null || same.length > 1 ? row : { ...row, account: null, accountLabel: '' };
  });
}

/** O nome que entra no texto: o do modelo, ou com a conta (ou o agente) quando ele já nomeia outra escolha. */
export function modelTokenFor(choice: ModelMention, held: readonly ContextRef[]): string {
  const taken = held.find((ref): ref is ModelRef => ref.kind === 'model' && ref.token === choice.name);
  const same = taken && taken.provider === choice.provider && taken.model === choice.model && taken.account === (choice.account ?? '');
  return !taken || same ? choice.name : `${choice.name} (${choice.accountLabel || providerName(choice.provider as SessionInfo['provider'])})`;
}

export function modelRefFrom(choice: ModelMention, held: readonly ContextRef[]): ModelRef {
  return {
    kind: 'model', provider: choice.provider, model: choice.model, label: choice.name,
    account: choice.account ?? '', accountLabel: choice.accountLabel, token: modelTokenFor(choice, held), comment: '',
  };
}
