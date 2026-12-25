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

interface OfferFilter { id: string; name: string; count: number }

/** `family` vazia é o grupo dos que não têm família. `first` e `last` são as pontas do cartão. */
type OfferLine<R> = { key: string } & (
  | { kind: 'title'; title: 'favorites' | 'recents' | 'families' }
  // `routes` são os provedores dentro do filtro; `all`, todos.
  | { kind: 'model'; label: string; routes: Offered<R>[]; all: Offered<R>[]; nested: boolean }
  | { kind: 'family'; family: string; count: number; sample: string; open: boolean }
  | { kind: 'older'; count: number }
  | { kind: 'search-all'; count: number });
export type OfferEntry<R> = OfferLine<R> & { first: boolean; last: boolean };

interface Merged<R> { same: string; label: string; family: string; order: number; released: number; all: Offered<R>[]; text?: string }

/** Os modelos com a oferta, sem a linha "Padrão"; `null` com servidor antigo, que não a manda: ali a lista segue por provedor. */
export function offeredRows<R extends OfferedRow>(rows: readonly R[]): Offered<R>[] | null {
  const models = rows.filter((row) => !!row.id);
  return models.length && models.every((row): row is Offered<R> => !!row.offer?.same) ? models : null;
}

type OfferPay = 'free' | 'go' | 'usd' | null;

/** Preço zerado fora do OpenCode não é grátis nem se sabe o que é (assinatura, catálogo sem preço): fica sem rótulo. */
export function offerPay(offer: ModelOffer): OfferPay {
  if (offer.free) return 'free';
  if (offer.provider === GO) return 'go';
  return offer.price && offer.price[0] + offer.price[1] > 0 ? 'usd' : null;
}

// Preço zerado de outro provedor costuma ser login por assinatura: vem antes do que é cobrado por uso.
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

// A lista é a mesma entre as teclas da busca: junta e ordena uma vez.
const mergedRows = new WeakMap<object, unknown>();

function merge<R extends OfferedRow>(rows: readonly Offered<R>[]): Merged<R>[] {
  const ready = mergedRows.get(rows) as Merged<R>[] | undefined;
  if (ready) return ready;
  const models = new Map<string, Merged<R>>();
  for (const row of rows) {
    const { same, family, family_order = 0, released = 0 } = row.offer;
    const known = models.get(same);
    if (known) { known.all.push(row); known.released = Math.max(known.released, released); }
    else models.set(same, { same, label: '', family: family ?? '', order: family_order, released, all: [row] });
  }
  const sizes = new Map<string, number>();
  for (const model of models.values()) {
    model.all.sort(byRank);
    model.label = model.all.find((row) => !row.offer.free)?.label ?? model.all[0].label.replace(/\s+free$/i, '');
    sizes.set(model.family, (sizes.get(model.family) ?? 0) + 1);
  }
  const list = [...models.values()].map((model) => (!model.family || sizes.get(model.family) === 1 ? { ...model, family: '', order: Number.MAX_SAFE_INTEGER } : model))
    .sort((a, b) => a.order - b.order || a.family.localeCompare(b.family) || b.released - a.released);
  mergedRows.set(rows, list);
  return list;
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

/** O nome do provedor em "Usar por", com o id do modelo quando ele oferece dois com o mesmo nome. */
export const offerRouteName = <R extends OfferedRow>({ id, offer }: Offered<R>, routes: readonly Offered<R>[]) =>
  (routes.some((other) => other.id !== id && other.offer.provider === offer.provider && !!other.offer.free === !!offer.free)
    ? `${offer.provider_name} · ${id.slice(id.indexOf('/') + 1)}` : offer.provider_name);

const familySample = (label: string, family: string) => (label.toLowerCase().startsWith(family.toLowerCase()) ? label.slice(family.length).replace(/^[\s-]+/, '') || label : label);

export function offerEntries<R extends OfferedRow>(rows: readonly Offered<R>[], look: {
  filter: string; query: string; favorites: ReadonlySet<string>; recents: readonly string[];
  /** Família aberta; `null` é nenhuma. */
  family: string | null; older: boolean;
  /** Resultados de outros agentes que o filtro esconde: contam em "Buscar em todos". */
  elsewhere?: number;
  /** A lista mistura agentes: a busca também acha pelo nome deste. */
  mixed?: boolean;
}): OfferEntry<R>[] {
  const words = fold(look.query).split(/[\s-]+/).filter(Boolean);
  const finds = (text: string) => words.every((word) => text.includes(word) || (!!look.mixed && word.length > 3 && 'opencode'.startsWith(word)));
  const routeText = (model: Merged<R>, row: Offered<R>) => fold(`${model.label} ${model.family} ${row.label} ${row.offer.provider_name} ${row.id}`);
  const models = merge(rows);
  const hits = !words.length ? models : models.filter((model) => finds(model.text ??= model.all.map((row) => routeText(model, row)).join(' ')));
  type Shown = Merged<R> & { routes: Offered<R>[] };
  const narrow = (model: Shown, keep: (row: Offered<R>) => boolean): Shown => {
    const routes = model.routes.filter(keep);
    return routes.length ? { ...model, routes } : model;
  };
  // Quem busca pelo provedor quer o modelo por ele, e não pelo preferido.
  const pool = hits.map((model): Shown => ({ ...model, routes: model.all.filter((row) => within(row.offer, look.filter)) })).filter((model) => model.routes.length)
    .map((model) => (words.length ? narrow(model, (row) => finds(routeText(model, row))) : model));
  const out: OfferLine<R>[] = [];
  const add = (block: string, list: readonly Shown[], nested = false) => {
    for (const { same, label, routes, all } of list) out.push({ kind: 'model', key: `${block}:${same}`, label, routes, all, nested });
  };
  if (!pool.length) {
    const count = hits.length + (look.elsewhere ?? 0);
    if (count) out.push({ kind: 'search-all', key: 'search-all', count });
  } else if (words.length || pool.length <= FLAT_MAX) add('model', pool);
  else {
    const taken = new Set<string>();
    // O provedor marcado ou usado vem antes do preferido; os outros ficam, para a linha achar o que está em uso.
    const holding = (ids: Iterable<string>, keep: (id: string, saved: string) => boolean) => [...ids].flatMap((saved) => {
      const model = pool.find((it) => it.all.some((row) => row.id === saved));
      if (!model || taken.has(model.same)) return [];
      taken.add(model.same);
      return [{ ...model, routes: [...model.routes].sort((a, b) => Number(keep(b.id, saved)) - Number(keep(a.id, saved))) }];
    });
    const starred = holding(look.favorites, (id) => look.favorites.has(id));
    const recent = holding(look.recents, (id, saved) => id === saved).slice(0, RECENTS);
    if (starred.length) { out.push({ kind: 'title', key: 'favorites', title: 'favorites' }); add('favorite', starred); }
    if (recent.length) { out.push({ kind: 'title', key: 'recents', title: 'recents' }); add('recent', recent); }
    out.push({ kind: 'title', key: 'families', title: 'families' });
    const families = new Map<string, Shown[]>();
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
  return out.map((entry, n) => ({ ...entry, first: !n || out[n - 1].kind === 'title', last: n === out.length - 1 || out[n + 1].kind === 'title' }));
}
