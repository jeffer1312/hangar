// Ordem das sessões escolhida à mão (Mover para cima/baixo), guardada no aparelho. Mesma regra do nativo
// (desktop-native/src/app/manual_order.rs): chaves `<servidor>::<nome>`.
export type SessionOrder = 'auto' | 'manual';

/** A posição de cada sessão na ordem; repetida vale a primeira. */
export function orderRanks(order: readonly string[]): Map<string, number> {
  const out = new Map<string, number>();
  order.forEach((key, at) => { if (!out.has(key)) out.set(key, at); });
  return out;
}

/** As linhas pela posição na ordem; as que não estão nela vão para o fim, por nome. */
export function sortByOrder<T extends { serverId: string; name: string }>(rows: readonly T[], ranks: ReadonlyMap<string, number>): T[] {
  const at = (r: T) => ranks.get(`${r.serverId}::${r.name}`) ?? Infinity;
  // Infinity - Infinity é NaN, que cai no desempate por nome.
  return [...rows].sort((a, b) => at(a) - at(b) || a.name.localeCompare(b.name));
}

/** A ordem que começa com a da tela (`shown`); as guardadas fora dela (máquina desligada) ficam no fim. */
export function seededOrder(order: readonly string[], shown: readonly string[]): string[] {
  return [...new Set([...shown, ...order])];
}

/** A ordem depois de trocar o bloco de `selected` pelo vizinho (`step` -1 ou 1) na seção dele. `sections`: os blocos
 *  de cada seção na ordem da tela; grupo é um bloco só. As sessões da seção trocam de lugar só entre as posições que já
 *  ocupavam: as de outras seções e máquinas não se mexem. `null` na ponta ou fora das seções. */
export function movedOrder(order: readonly string[], sections: readonly (readonly (readonly string[])[])[], selected: string, step: -1 | 1): string[] | null {
  const section = sections.findIndex((blocks) => blocks.some((b) => b.includes(selected)));
  if (section < 0) return null;
  const blocks = [...sections[section]];
  const at = blocks.findIndex((b) => b.includes(selected));
  const to = at + step;
  if (to < 0 || to >= blocks.length) return null;
  [blocks[at], blocks[to]] = [blocks[to], blocks[at]];
  // Sessão nova ainda fora da ordem entra no fim, onde a tela já a mostra.
  const full = seededOrder([], [...order, ...sections.flat(2)]);
  const placed = blocks.flat();
  const slots = placed.map((key) => full.indexOf(key)).sort((a, b) => a - b);
  slots.forEach((slot, i) => { full[slot] = placed[i]; });
  return full;
}

/** A ordem com a sessão renomeada no mesmo lugar. */
export function renamedInOrder(order: readonly string[], from: string, to: string): string[] | null {
  if (from === to || !order.includes(from)) return null;
  // Uma entrada antiga com o nome novo (sessão já fechada) sai, senão a renomeada herdaria o lugar dela.
  return order.filter((key) => key !== to).map((key) => (key === from ? to : key));
}
