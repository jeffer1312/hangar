import { describe, expect, it } from 'vitest';
import { knownFilter, OFFER_ALL, OFFER_FREE, offeredRows, offerEntries, offerFilters, offerPay, offerRouteName, offerRoutes, type ModelOffer, type OfferEntry } from './openCodeOffers';

const NAMES: Record<string, string> = { opencode: 'OpenCode', 'opencode-go': 'OpenCode Go', venice: 'Venice AI' };
const row = (provider: string, label: string, same: string, family: string | null, released: number, more: Partial<ModelOffer> = {}) =>
  ({ id: `${provider}/${label}`, label, offer: { provider, provider_name: NAMES[provider], same, family, family_order: family === 'Claude' ? 0 : 5, released, price: [4, 20] as [number, number], ...more } });
const claudes = Array.from({ length: 9 }, (_, n) => row('opencode', `Claude ${n}`, `claude${n}`, 'Claude', n));
const rows = [
  ...claudes,
  row('venice', 'GLM 5.4', 'glm5.4', 'GLM', 50, { price: [2, 5] }),
  row('opencode', 'GLM-5.4', 'glm5.4', 'GLM', 50),
  row('opencode-go', 'GLM-5.4', 'glm5.4', 'GLM', 50),
  row('opencode', 'GLM-5.3', 'glm5.3', 'GLM', 40),
  row('opencode', 'Muse 1 Free', 'muse1', 'Muse', 30, { free: true, price: [0, 0] }),
  row('venice', 'Arlen', 'arlen', 'Arlen', 20),
];
const look = { filter: OFFER_ALL, query: '', favorites: new Set<string>(), recents: [] as string[], family: null, older: false };
const text = (entries: OfferEntry<(typeof rows)[number]>[]) => entries.map((entry) => entry.kind === 'title' ? `# ${entry.title}`
  : entry.kind === 'family' ? `> ${entry.family} ${entry.count}` : entry.kind === 'model' ? entry.label : `${entry.kind} ${entry.count}`);

describe('ofertas do OpenCode', () => {
  it('fecha a lista em famílias, e quem está sozinho na sua vai para o grupo sem nome', () => {
    expect(text(offerEntries(rows, look))).toEqual(['# families', '> Claude 9', '> GLM 2', '>  2']);
  });

  it('a família aberta mostra os mais novos e guarda os antigos', () => {
    const open = offerEntries(rows, { ...look, family: 'Claude' });
    expect(text(open).slice(1, 10)).toEqual(['> Claude 9', 'Claude 8', 'Claude 7', 'Claude 6', 'Claude 5', 'Claude 4', 'Claude 3', 'older 3', '> GLM 2']);
    expect(text(offerEntries(rows, { ...look, family: 'Claude', older: true }))).toContain('Claude 0');
  });

  it('o mesmo modelo é uma linha só, com o Go antes do mais barato e do mais caro', () => {
    expect(offerRoutes(rows, 'venice/GLM 5.4').map((it) => it.offer.provider)).toEqual(['opencode-go', 'venice', 'opencode']);
    expect(text(offerEntries(rows, { ...look, query: 'glm 5.4' }))).toEqual(['GLM-5.4']);
  });

  it('favoritos e recentes não repetem o modelo entre si', () => {
    const entries = offerEntries(rows, { ...look, favorites: new Set(['venice/GLM 5.4', 'saiu/da-lista']), recents: ['opencode/GLM-5.4', 'venice/Arlen'] });
    expect(text(entries).slice(0, 5)).toEqual(['# favorites', 'GLM-5.4', '# recents', 'Arlen', '# families']);
    const filtered = offerEntries([...rows, ...[20, 21, 22].map((n) => row('opencode', `Claude ${n}`, `claude${n}`, 'Claude', n))], { ...look, filter: 'opencode', favorites: new Set(['venice/GLM 5.4']) });
    expect(text(filtered).slice(0, 2)).toEqual(['# favorites', 'GLM-5.4']);
  });

  it('os filtros contam modelos, e o do OpenCode deixa os grátis no filtro deles', () => {
    expect(offerFilters(rows).map(({ id, name, count }) => [id, name, count])).toEqual([
      [OFFER_ALL, '', 13], [OFFER_FREE, '', 1], ['opencode-go', 'Go', 1], ['opencode', 'OpenCode', 11], ['venice', 'Venice AI', 2]]);
    expect(text(offerEntries(rows, { ...look, filter: OFFER_FREE }))).toEqual(['Muse 1']);
    expect(knownFilter(rows, 'provedor-que-saiu')).toBe(OFFER_ALL);
  });

  it('a busca respeita o filtro e diz quantos há fora dele', () => {
    expect(text(offerEntries(rows, { ...look, filter: 'opencode-go', query: 'arlen' }))).toEqual(['search-all 1']);
    expect(offerEntries(rows, { ...look, query: 'nada disso' })).toEqual([]);
    expect(text(offerEntries(rows, { ...look, filter: 'opencode-go', query: 'sol', elsewhere: 2 }))).toEqual(['search-all 2']);
  });

  it('preço zerado de outro provedor não vira grátis', () => {
    expect(offerPay(rows.at(-2)!.offer)).toBe('free');
    expect(offerPay({ ...rows[0].offer, provider: 'openai', price: [0, 0] })).toBeNull();
  });

  it('buscar pelo provedor, favoritar e usar de novo mantêm o provedor da pessoa', () => {
    const lead = (entries: OfferEntry<(typeof rows)[number]>[]) => entries.flatMap((entry) => (entry.kind === 'model' ? [entry.routes[0].id] : []));
    expect(lead(offerEntries(rows, { ...look, query: 'venice glm' }))).toEqual(['venice/GLM 5.4']);
    expect(lead(offerEntries(rows, { ...look, favorites: new Set(['venice/GLM 5.4']) }))).toEqual(['venice/GLM 5.4']);
    const used = offerEntries(rows, { ...look, recents: ['opencode/GLM-5.4'] });
    expect(lead(used)).toEqual(['opencode/GLM-5.4']);
    expect(used.flatMap((entry) => (entry.kind === 'model' ? entry.routes : []))).toHaveLength(3);
  });

  it('o nome do agente só acha os modelos na lista que mistura agentes', () => {
    expect(text(offerEntries(rows, { ...look, query: 'opencode arlen', mixed: true }))).toEqual(['Arlen']);
    expect(offerEntries(rows, { ...look, query: 'opencode arlen' })).toEqual([]);
  });

  it('dois modelos de mesmo nome num provedor se distinguem pelo id', () => {
    const twins = [row('venice', 'GLM', 'glm', 'GLM', 1), { ...row('venice', 'GLM', 'glm', 'GLM', 1), id: 'venice/glm-2026' }, row('opencode', 'GLM', 'glm', 'GLM', 1)];
    expect(twins.map((it) => offerRouteName(it, twins))).toEqual(['Venice AI · GLM', 'Venice AI · glm-2026', 'OpenCode']);
  });

  it('sem a oferta do servidor não há lista por família, e a linha do padrão não conta', () => {
    expect(offeredRows([{ id: '', label: 'Padrão' }, { id: 'a/b', label: 'B' }])).toBeNull();
    expect(offeredRows([{ id: '', label: 'Padrão' }, rows[0]])).toEqual([rows[0]]);
  });
});
