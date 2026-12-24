/** Uma linha da lista de modelos; sem `provider` ela não pertence a grupo (o "Padrão" da sessão nova). */
export interface OpenCodeModelRow { id: string; label: string; provider?: string }

export type OpenCodeModelEntry<T> =
  | { kind: 'title'; key: string; title: string }
  | { kind: 'model'; key: string; row: T; favorite: boolean; inFavorites: boolean };

const providerId = (id: string) => id.slice(0, Math.max(0, id.indexOf('/')));

/** Servidor antigo não manda o nome: vale o id do provedor, que vem no começo do id do modelo. */
export const openCodeProviderName = (model: { id: string; provider_name?: string }) => model.provider_name || providerId(model.id);

/** Favoritos no topo e depois cada provedor, na ordem que o OpenCode manda. Na busca só ficam os provedores. */
export function openCodeModelEntries<T extends OpenCodeModelRow>(
  rows: T[], favorites: ReadonlySet<string>, query: string, favoritesTitle: string,
): OpenCodeModelEntry<T>[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const visible = rows.filter((row) => {
    const text = `${row.label} ${row.provider ?? ''} ${row.id}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });
  const model = (row: T, inFavorites = false): OpenCodeModelEntry<T> =>
    ({ kind: 'model', key: `${inFavorites ? 'favorite' : 'model'}:${row.id}`, row, favorite: favorites.has(row.id), inFavorites });
  const entries = visible.filter((row) => !row.provider).map((row) => model(row));
  const starred = words.length ? [] : visible.filter((row) => row.provider && favorites.has(row.id));
  if (starred.length) entries.push({ kind: 'title', key: 'favorites', title: favoritesTitle }, ...starred.map((row) => model(row, true)));
  const groups = new Map<string, OpenCodeModelEntry<T>[]>();
  for (const row of visible) {
    if (!row.provider) continue;
    const id = providerId(row.id);
    const group = groups.get(id) ?? [{ kind: 'title', key: `provider:${id}`, title: row.provider }];
    group.push(model(row));
    groups.set(id, group);
  }
  return [...entries, ...[...groups.values()].flat()];
}
