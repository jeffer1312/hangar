import { fold } from './accountsList';
import type { ModelOffer } from './openCodeOffers';

/** Uma linha da lista de modelos; sem `provider` ela não pertence a grupo (o "Padrão" da sessão nova). */
export interface OpenCodeModelRow { id: string; label: string; provider?: string; free?: boolean; offer?: ModelOffer | null; selected?: boolean }

export type OpenCodeModelEntry =
  | { kind: 'title'; key: string; title: string }
  | { kind: 'model'; key: string; row: OpenCodeModelRow; favorite: boolean; inFavorites: boolean };

/** Servidor antigo não manda o nome do provedor: vale o id dele, que vem no começo do id do modelo. */
export const openCodeModelRow = (model: { id: string; name?: string; provider_name?: string; free?: boolean; offer?: ModelOffer | null }, selected: boolean): OpenCodeModelRow =>
  ({ id: model.id, label: model.name || model.id, provider: model.provider_name || model.id.split('/')[0], free: model.free, offer: model.offer, selected });

/** Favoritos no topo e depois cada provedor, na ordem que o OpenCode manda. Na busca só ficam os provedores. */
export function openCodeModelEntries(
  rows: OpenCodeModelRow[], favorites: ReadonlySet<string>, query: string, favoritesTitle: string,
): OpenCodeModelEntry[] {
  const words = fold(query).split(/\s+/).filter(Boolean);
  const visible = rows.filter((row) => {
    const text = fold(`${row.label} ${row.provider ?? ''} ${row.id}`);
    return words.every((word) => text.includes(word));
  });
  const model = (row: OpenCodeModelRow, inFavorites = false): OpenCodeModelEntry =>
    ({ kind: 'model', key: `${inFavorites ? 'favorite' : 'model'}:${row.id}`, row, favorite: favorites.has(row.id), inFavorites });
  const entries = visible.filter((row) => !row.provider).map((row) => model(row));
  const starred = words.length ? [] : visible.filter((row) => row.provider && favorites.has(row.id));
  if (starred.length) entries.push({ kind: 'title', key: 'favorites', title: favoritesTitle }, ...starred.map((row) => model(row, true)));
  const groups = new Map<string, OpenCodeModelEntry[]>();
  for (const row of visible) {
    if (!row.provider) continue;
    const group = groups.get(row.provider) ?? [{ kind: 'title', key: `provider:${row.provider}`, title: row.provider }];
    group.push(model(row));
    groups.set(row.provider, group);
  }
  return [...entries, ...[...groups.values()].flat()];
}
