/** O vão entre duas peças. */
export const PIECE_GAP = 12;

/** O topo da peça `from` quando ela fica no lugar `to`; `heights` na ordem da tela. */
export function slotTop(heights: readonly number[], from: number, to: number): number {
  'worklet';
  let top = 0;
  for (let i = 0, before = 0; i < heights.length && before < to; i++) {
    if (i === from) continue;
    top += heights[i] + PIECE_GAP;
    before++;
  }
  return top;
}

/** O lugar em que a peça cai, arrastada `dy`: ela passa a vizinha quando a borda da frente cruza o meio dela, e a alta não precisa andar a própria altura. */
export function dropIndex(heights: readonly number[], from: number, dy: number): number {
  'worklet';
  const top = slotTop(heights, from, from) + dy;
  const bottom = top + heights[from];
  let to = from;
  let edge = slotTop(heights, from, from);
  if (dy > 0) {
    edge += heights[from] + PIECE_GAP;
    for (let i = from + 1; i < heights.length; i++) {
      if (bottom > edge + heights[i] / 2) to = i;
      edge += heights[i] + PIECE_GAP;
    }
  } else {
    for (let i = from - 1; i >= 0; i--) {
      edge -= heights[i] + PIECE_GAP;
      if (top < edge + heights[i] / 2) to = i;
    }
  }
  return to;
}

/** Quanto a peça `index` anda para abrir o lugar da que está na mão. */
export function pieceShift(heights: readonly number[], index: number, from: number, to: number): number {
  'worklet';
  const room = heights[from] + PIECE_GAP;
  if (from < index && index <= to) return -room;
  return to <= index && index < from ? room : 0;
}
