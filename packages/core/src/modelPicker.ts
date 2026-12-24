// A lista do seletor de modelos do celular: os modelos de vários agentes, os favoritos e a busca entre eles.
import { fold } from './accountsList';
import type { AgentAccount } from './agentModels';
import { providerName } from './format';
import type { SessionInfo } from './types';

/** Uma linha do seletor. `group` é o provedor do modelo no agente que tem mais de um; id vazio é o "Padrão". */
export interface PickerRow {
  agent: string;
  id: string;
  label: string;
  hint?: string;
  group?: string;
  free?: boolean;
  selected?: boolean;
  disabled?: boolean;
}

export type PickerEntry =
  | { kind: 'title'; key: string; title: string }
  | { kind: 'model'; key: string; row: PickerRow; favorite: boolean; first: boolean; last: boolean; place?: string };

export const PICKER_FAVORITES = 'favorites';

/** O id do OpenCode já é `provedor/modelo` e fica sem prefixo: é como os favoritos dele sempre foram gravados. */
export const modelFavoriteKey = (agent: string, id: string) => (agent === 'opencode' ? id : `${agent}:${id}`);

/** As linhas à vista: a busca olha todos os agentes; sem ela, os favoritos na ordem em que foram marcados ou a aba do agente,
 *  em um cartão por provedor. Fora da aba do agente a linha diz de onde o modelo vem. */
export function pickerEntries(rows: readonly PickerRow[], favorites: ReadonlySet<string>, tab: string, query: string): PickerEntry[] {
  const words = fold(query).split(/\s+/).filter(Boolean);
  const card = (cards: readonly PickerRow[], named: boolean): PickerEntry[] => cards.map((row, n) => {
    const agent = providerName(row.agent as SessionInfo['provider']);
    const key = modelFavoriteKey(row.agent, row.id);
    return { kind: 'model', key: `${row.agent}:${row.id}`, row, favorite: favorites.has(key), first: n === 0, last: n === cards.length - 1,
      place: named ? [agent, row.group].filter(Boolean).join(' · ') : undefined };
  });
  if (words.length) {
    return card(rows.filter((row) => {
      const text = fold(`${row.label} ${row.group ?? ''} ${row.id} ${providerName(row.agent as SessionInfo['provider'])}`);
      return !!row.id && words.every((word) => text.includes(word));
    }), true);
  }
  if (tab === PICKER_FAVORITES) {
    const order = [...favorites];
    const at = (row: PickerRow) => order.indexOf(modelFavoriteKey(row.agent, row.id));
    return card(rows.filter((row) => !!row.id && at(row) >= 0).sort((a, b) => at(a) - at(b)), true);
  }
  const groups = new Map<string, PickerRow[]>([['', []]]);
  for (const row of rows) {
    if (row.agent !== tab) continue;
    const group = groups.get(row.group ?? '');
    if (group) group.push(row); else groups.set(row.group ?? '', [row]);
  }
  return [...groups].flatMap(([title, list]) => [
    ...(title ? [{ kind: 'title' as const, key: `group:${title}`, title }] : []), ...card(list, false),
  ]);
}

const PROVIDER_LISTS = new Set(['opencode', 'pi', 'omp', 'kimi']);

/** Os modelos dos agentes pedidos, sem repetir o mesmo modelo entre as contas de um agente. */
export function agentPickerRows(accounts: readonly AgentAccount[], agents: readonly string[]): PickerRow[] {
  const rows = new Map<string, PickerRow>();
  for (const { provider, label, models } of accounts) {
    if (!agents.includes(provider)) continue;
    for (const model of models) {
      const key = `${provider}:${model.id}`;
      if (!rows.has(key)) rows.set(key, { agent: provider, id: model.id, label: model.name, group: PROVIDER_LISTS.has(provider) ? label : undefined });
    }
  }
  return [...rows.values()];
}

/** A conta que recebe a conversa num modelo de outro agente: a de menos uso entre as que o têm. */
export function handoffAccount(accounts: readonly AgentAccount[], agent: string, model: string): AgentAccount | null {
  const able = accounts.filter((row) => row.provider === agent && !!row.credential && row.models.some((it) => it.id === model));
  return able.reduce<AgentAccount | null>((best, row) => (best && (best.used_pct ?? 0) <= (row.used_pct ?? 0) ? best : row), null);
}
