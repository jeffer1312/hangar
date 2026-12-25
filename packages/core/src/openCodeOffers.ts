// A lista do seletor para os modelos do OpenCode, que repete o mesmo modelo em vários provedores: cada um aparece uma vez,
// por família, com os provedores que o oferecem. O app de computador segue as mesmas regras em
// `desktop-native/src/app/controls/offers.rs`; mudou aqui, muda lá.
import { fold } from './accountsList';

export interface ModelOffer {
  provider: string;
  provider_name: string;
  free?: boolean;
  /** Igual nas ofertas do mesmo modelo, em qualquer provedor. */
  same: string;
  family?: string | null;
  family_order?: number;
  /** Lançamento em milissegundos Unix; 0 quando o OpenCode não sabe. */
  released?: number;
  /** US$ por milhão de tokens, entrada e saída. */
  price?: [number, number] | null;
}

export interface OfferedRow { id: string; label: string; offer?: ModelOffer | null }
type Offered<R> = R & { offer: ModelOffer };

export const OFFER_ALL = 'all';
export const OFFER_FREE = 'free';
const GO = 'opencode-go';
const ZEN = 'opencode';
/** Até aqui a lista cabe sem famílias. */
const FLAT_MAX = 12;
const NEWEST = 6;
const RECENTS = 3;

export interface OfferFilter { id: string; name: string; count: number }

/** `family` vazia é o grupo dos que não têm família. `first` e `last` são as pontas do cartão. */
export type OfferEntry<R> = { key: string; first: boolean; last: boolean } & (
  | { kind: 'title'; title: 'favorites' | 'recents' | 'families' }
  | { kind: 'model'; label: string; routes: Offered<R>[]; nested: boolean }
  | { kind: 'family'; family: string; count: number; sample: string; open: boolean }
  | { kind: 'older'; count: number }
  | { kind: 'search-all'; count: number });

interface Merged<R> { same: string; label: string; family: string; order: number; released: number; routes: Offered<R>[] }

/** Servidor antigo não manda a oferta: ali a lista continua por provedor. */
export const hasOffers = <R extends OfferedRow>(rows: readonly R[]): rows is Offered<R>[] => rows.length > 0 && rows.every((row) => !!row.offer?.same);

export type OfferPay = 'free' | 'go' | 'usd' | null;

/** Preço zerado fora do OpenCode não é grátis nem se sabe o que é (assinatura, catálogo sem preço): fica sem rótulo. */
export function offerPay(offer: ModelOffer): OfferPay {
  if (offer.free) return 'free';
  if (offer.provider === GO) return 'go';
  return offer.price && offer.price[0] + offer.price[1] > 0 ? 'usd' : null;
}

function rank(offer: ModelOffer): number {
  if (offer.free) return 0;
  if (offer.provider === GO) return 1;
  return offer.price ? 2 + offer.price[0] + offer.price[1] : Infinity;
}

// O grátis do OpenCode tem filtro próprio: no dele ficam os pagos.
const within = (offer: ModelOffer, filter: string) => filter === OFFER_ALL
  || (filter === OFFER_FREE ? !!offer.free : offer.provider === filter && !(offer.provider === ZEN && offer.free));

const byRank = <R extends OfferedRow>(a: Offered<R>, b: Offered<R>) => {
  const [x, y] = [rank(a.offer), rank(b.offer)];
  return x === y ? 0 : x - y;
};

function merge<R extends OfferedRow>(rows: readonly Offered<R>[]): Merged<R>[] {
  const models = new Map<string, Merged<R>>();
  for (const row of rows) {
    const { same, family, family_order = 0, released = 0 } = row.offer;
    const known = models.get(same);
    if (known) { known.routes.push(row); known.released = Math.max(known.released, released); }
    else models.set(same, { same, label: '', family: family ?? '', order: family_order, released, routes: [row] });
  }
  const sizes = new Map<string, number>();
  for (const model of models.values()) {
    model.routes.sort(byRank);
    model.label = model.routes.find((row) => !row.offer.free)?.label ?? model.routes[0].label.replace(/\s+free$/i, '');
    sizes.set(model.family, (sizes.get(model.family) ?? 0) + 1);
  }
  const list = [...models.values()].map((model) => (sizes.get(model.family) === 1 ? { ...model, family: '' } : model));
  return list.sort((a, b) => Number(!a.family) - Number(!b.family) || (a.family ? a.order - b.order || a.family.localeCompare(b.family) : 0) || b.released - a.released);
}

/** Todos, grátis e cada provedor, com quantos modelos cada um mostra. */
export function offerFilters<R extends OfferedRow>(rows: readonly Offered<R>[]): OfferFilter[] {
  const names = new Map(rows.map(({ offer }) => [offer.provider, offer.provider_name.replace(/^OpenCode (?=.)/, '')]));
  const first = [GO, ZEN].filter((id) => names.has(id));
  const ids = [OFFER_ALL, OFFER_FREE, ...first, ...[...names.keys()].filter((id) => !first.includes(id))];
  return ids.map((id) => ({ id, name: names.get(id) ?? '', count: new Set(rows.filter((row) => within(row.offer, id)).map((row) => row.offer.same)).size }))
    .filter(({ id, count }) => id === OFFER_ALL || count > 0);
}

/** O filtro guardado pode ser de um provedor que saiu. */
export const knownFilter = <R extends OfferedRow>(rows: readonly Offered<R>[], filter: string) =>
  (rows.some((row) => within(row.offer, filter)) ? filter : OFFER_ALL);

/** Todos os provedores do modelo de `id`, o preferido antes. */
export function offerRoutes<R extends OfferedRow>(rows: readonly Offered<R>[], id: string): Offered<R>[] {
  const same = rows.find((row) => row.id === id)?.offer.same;
  return same === undefined ? [] : rows.filter((row) => row.offer.same === same).sort(byRank);
}

const familySample = (label: string, family: string) => (label.toLowerCase().startsWith(family.toLowerCase()) ? label.slice(family.length).replace(/^[\s-]+/, '') || label : label);

export function offerEntries<R extends OfferedRow>(rows: readonly Offered<R>[], look: {
  filter: string; query: string; favorites: ReadonlySet<string>; recents: readonly string[];
  /** Família aberta; `null` é nenhuma. */
  family: string | null; older: boolean;
}): OfferEntry<R>[] {
  const words = fold(look.query).split(/[\s-]+/).filter(Boolean);
  const all = merge(rows);
  const hits = !words.length ? all : all.filter((model) => {
    const text = fold([model.label, model.family, ...model.routes.map((row) => `${row.label} ${row.offer.provider_name} ${row.id}`)].join(' '));
    return words.every((word) => text.includes(word));
  });
  const pool = hits.map((model) => ({ ...model, routes: model.routes.filter((row) => within(row.offer, look.filter)) })).filter((model) => model.routes.length);
  type Bare = OfferEntry<R> extends infer E ? E extends unknown ? Omit<E, 'first' | 'last'> : never : never;
  const out: Bare[] = [];
  const add = (block: string, list: readonly Merged<R>[], nested = false) => {
    for (const { same, label, routes } of list) out.push({ kind: 'model', key: `${block}:${same}`, label, routes, nested });
  };
  if (!pool.length) {
    if (hits.length) out.push({ kind: 'search-all', key: 'search-all', count: hits.length });
  } else if (words.length || pool.length <= FLAT_MAX) add('model', pool);
  else {
    const holding = (ids: Iterable<string>, skip: readonly Merged<R>[]) => {
      const found = new Set<Merged<R>>();
      for (const id of ids) {
        const model = pool.find((it) => it.routes.some((row) => row.id === id));
        if (model && !skip.includes(model)) found.add(model);
      }
      return [...found];
    };
    const starred = holding(look.favorites, []);
    const recent = holding(look.recents, starred).slice(0, RECENTS);
    if (starred.length) { out.push({ kind: 'title', key: 'favorites', title: 'favorites' }); add('favorite', starred); }
    if (recent.length) { out.push({ kind: 'title', key: 'recents', title: 'recents' }); add('recent', recent); }
    out.push({ kind: 'title', key: 'families', title: 'families' });
    const families = new Map<string, Merged<R>[]>();
    for (const model of pool) families.set(model.family, [...(families.get(model.family) ?? []), model]);
    for (const [family, list] of families) {
      const open = look.family === family;
      out.push({ kind: 'family', key: `family:${family}`, family, count: list.length, open, sample: list.slice(0, 3).map(({ label }) => familySample(label, family)).join(', ') });
      if (!open) continue;
      const cut = !look.older && list.length > NEWEST + 1;
      add('model', cut ? list.slice(0, NEWEST) : list, true);
      if (cut) out.push({ kind: 'older', key: 'older', count: list.length - NEWEST });
    }
  }
  return out.map((entry, n) => ({ ...entry, first: !n || out[n - 1].kind === 'title', last: n === out.length - 1 || out[n + 1].kind === 'title' }) as OfferEntry<R>);
}
