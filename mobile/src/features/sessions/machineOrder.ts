// Ordem das máquinas escolhida à mão (Mover para cima/baixo no cabeçalho da máquina), guardada no aparelho. Mesma
// regra do nativo (desktop-native/src/app/machine_order.rs): ids das máquinas; quem não está na ordem fica no fim,
// na ordem em que já vinha.
import { HIDDEN_SECTION_ID } from './sessionSections';

/** `items` na ordem guardada; os que não estão nela vêm depois, na ordem em que já estavam. */
export function orderMachines<T>(items: readonly T[], id: (item: T) => string, order: readonly string[]): T[] {
  const at = (item: T) => { const i = order.indexOf(id(item)); return i < 0 ? Number.MAX_SAFE_INTEGER : i; };
  return [...items].sort((a, b) => at(a) - at(b));
}

// As máquinas à vista (`shown`, na ordem da tela) trocadas por `next` nos lugares que já ocupavam: a guardada fora
// da vista não sai do lugar, e a que ainda não tinha lugar entra no fim.
function placed(order: readonly string[], shown: readonly string[], next: readonly string[]): string[] {
  const full = [...new Set([...order, ...shown])];
  const slots = next.map((id) => full.indexOf(id)).sort((a, b) => a - b);
  slots.forEach((slot, i) => { full[slot] = next[i]; });
  return full;
}

/** A ordem depois de `id` trocar de lugar com a vizinha entre as `shown`; `null` na ponta ou fora delas. */
export function movedMachine(order: readonly string[], shown: readonly string[], id: string, step: -1 | 1): string[] | null {
  const at = shown.indexOf(id);
  const to = at + step;
  if (at < 0 || to < 0 || to >= shown.length) return null;
  const next = [...shown];
  [next[at], next[to]] = [next[to], next[at]];
  return placed(order, shown, next);
}

/** Seção de máquina no agrupar por máquina: nem as do topo ("Aguardando", "Trabalhando") nem "Ocultas". */
export const isMachineSection = (section: { id: string }) => !section.id.startsWith('state:') && section.id !== HIDDEN_SECTION_ID;

/** As seções das máquinas na ordem escolhida; as do topo e "Ocultas" ficam onde estão. */
export function orderMachineSections<T extends { id: string }>(sections: readonly T[], order: readonly string[]): T[] {
  const machines = orderMachines(sections.filter(isMachineSection), (s) => s.id, order);
  let next = 0;
  return sections.map((s) => (isMachineSection(s) ? machines[next++] : s));
}
