// A lista do seletor de modelos do celular: os modelos de vários agentes, os favoritos e a busca entre eles.
import { fold } from './accountsList';
import type { AgentAccount, AgentPending } from './agentModels';
import { OPENCODE_CREDENTIAL } from './api';
import { providerName } from './format';
import type { ModelOffer } from './openCodeOffers';
import type { SessionInfo } from './types';

/** Uma linha do seletor. `group` é o provedor do modelo no agente que tem mais de um; id vazio é o "Padrão". */
export interface PickerRow {
  agent: string;
  id: string;
  label: string;
  hint?: string;
  group?: string;
  free?: boolean;
  offer?: ModelOffer | null;
  selected?: boolean;
  disabled?: boolean;
}

export interface PickerEntry { key: string; row: PickerRow; favorite: boolean; first: boolean; last: boolean; place?: string }

export const PICKER_FAVORITES = 'favorites';

/** O id do OpenCode já é `provedor/modelo` e fica sem prefixo: é como os favoritos dele sempre foram gravados. */
export const modelFavoriteKey = (agent: string, id: string) => (agent === 'opencode' ? id : `${agent}:${id}`);

// As linhas são as mesmas entre as teclas: cada uma é normalizada uma vez.
const searchTexts = new WeakMap<PickerRow, string>();
function searchText(row: PickerRow): string {
  let text = searchTexts.get(row);
  if (text === undefined) searchTexts.set(row, text = fold(`${row.label} ${row.group ?? ''} ${row.id} ${providerName(row.agent as SessionInfo['provider'])}`));
  return text;
}

/** As linhas à vista: a busca olha todos os agentes; sem ela, os favoritos na ordem em que foram marcados ou a aba do agente,
 *  com os modelos do mesmo provedor juntos. Fora da aba do agente a linha diz de onde o modelo vem. */
export function pickerEntries(rows: readonly PickerRow[], favorites: ReadonlySet<string>, tab: string, query: string): PickerEntry[] {
  // O catálogo do Claude repete ids nas versões antigas: vale a primeira, que é a que o toque escolhe.
  const seen = new Set<string>();
  const unique = rows.filter((row) => { const key = modelFavoriteKey(row.agent, row.id); return !seen.has(key) && !!seen.add(key); });
  const words = fold(query).split(/[\s-]+/).filter(Boolean);
  const card = (cards: readonly PickerRow[], named: boolean): PickerEntry[] => cards.map((row, n) => {
    const agent = providerName(row.agent as SessionInfo['provider']);
    const key = modelFavoriteKey(row.agent, row.id);
    return { key, row, favorite: favorites.has(key), first: n === 0, last: n === cards.length - 1,
      place: named ? [agent, row.group].filter(Boolean).join(' · ') : undefined };
  });
  if (words.length) {
    return card(unique.filter((row) => {
      return !!row.id && words.every((word) => searchText(row).includes(word));
    }), true);
  }
  if (tab === PICKER_FAVORITES) {
    const known = new Map(unique.filter((row) => !!row.id).map((row) => [modelFavoriteKey(row.agent, row.id), row]));
    return card([...favorites].flatMap((key) => known.get(key) ?? []), true);
  }
  const groups = new Map<string, PickerRow[]>([['', []]]);
  for (const row of unique) {
    if (row.agent !== tab) continue;
    const group = groups.get(row.group ?? '');
    if (group) group.push(row); else groups.set(row.group ?? '', [row]);
  }
  return card([...groups.values()].flat(), false);
}

const PROVIDER_LISTS = new Set(['opencode', 'pi', 'omp', 'kimi']);

/** Os modelos dos agentes pedidos, sem repetir o mesmo modelo entre as contas de um agente. */
export function agentPickerRows(accounts: readonly AgentAccount[], agents: readonly string[]): PickerRow[] {
  const rows = new Map<string, PickerRow>();
  for (const { provider, label, models } of accounts) {
    if (!agents.includes(provider)) continue;
    for (const model of models) {
      const key = `${provider}:${model.id}`;
      if (!rows.has(key)) rows.set(key, { agent: provider, id: model.id, label: model.name, group: PROVIDER_LISTS.has(provider) ? model.offer?.provider_name ?? label : undefined,
        ...(model.offer ? { free: model.offer.free, offer: model.offer } : {}) });
    }
  }
  return [...rows.values()];
}

const FULL_PCT = 99;

/** A conta que recebe a conversa num modelo de outro agente: a de menos uso entre as que o têm. Conta cheia ou
 *  com leitura que falhou (sem login) não recebe, e a sem leitura de uso fica por último. */
export function handoffAccount(accounts: readonly AgentAccount[], agent: string, model: string, failed: readonly AgentPending[] = []): AgentAccount | null {
  // O OpenCode não tem conta: quem recebe é o próprio agente.
  if (agent === 'opencode') {
    const row = accounts.find((it) => it.provider === agent && it.models.some((known) => known.id === model));
    return row ? { ...row, label: providerName(agent), credential: OPENCODE_CREDENTIAL } : null;
  }
  const able = accounts.filter((row) => row.provider === agent && !!row.credential && (row.used_pct ?? 0) < FULL_PCT
    // A transferência só leva para a conta padrão do Antigravity.
    && (agent !== 'antigravity' || row.account === 'default')
    && !failed.some((it) => it.provider === agent && it.label === row.label) && row.models.some((it) => it.id === model));
  return able.reduce<AgentAccount | null>((best, row) => (best && (best.used_pct ?? FULL_PCT) <= (row.used_pct ?? FULL_PCT) ? best : row), null);
}
