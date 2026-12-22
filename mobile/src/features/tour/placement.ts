export type Rect = { x: number; y: number; width: number; height: number };

// Menos que meia peça de toque à mostra: a pessoa ainda não a vê, e o balão apontaria para o nada.
const MIN_SHOWN = 22;

/** O pedaço da peça que está à vista entre `top` e `bottom`; nulo quando ela está fora da tela. */
export function visiblePart(rect: Rect, screenWidth: number, top: number, bottom: number): Rect | null {
  const centre = rect.x + rect.width / 2;
  if (centre < 0 || centre > screenWidth) return null;
  const y = Math.max(rect.y, top);
  const height = Math.min(rect.y + rect.height, bottom) - y;
  return height > 0 && height >= Math.min(rect.height, MIN_SHOWN) ? { ...rect, y, height } : null;
}

/** Embaixo da peça, em cima dela ou, quando ela toma a tela, por cima dela no rodapé e sem seta. */
export function placeBalloon(hole: { y: number; height: number }, height: number, top: number, bottom: number, gap: number): { top: number; side: 'below' | 'above' | 'over' } {
  const end = hole.y + hole.height;
  if (bottom - end - gap >= height) return { top: end + gap, side: 'below' };
  if (hole.y - gap - top >= height) return { top: hole.y - gap - height, side: 'above' };
  return { top: Math.max(top, bottom - gap - height), side: 'over' };
}
