import { describe, expect, it } from 'vitest';
import { dropIndex, PIECE_GAP, pieceShift, slotTop } from './pieceDrag';

const heights = [100, 300, 60];

describe('arrastar a peça', () => {
  it('troca de lugar quando a borda da frente passa do meio da vizinha', () => {
    const middle = PIECE_GAP + 150;
    expect(dropIndex(heights, 0, middle)).toBe(0);
    expect(dropIndex(heights, 0, middle + 1)).toBe(1);
    expect(dropIndex(heights, 0, 2000)).toBe(2);
    expect(dropIndex(heights, 2, -(PIECE_GAP + 150))).toBe(2);
    expect(dropIndex(heights, 2, -(PIECE_GAP + 151))).toBe(1);
    expect(dropIndex(heights, 2, -2000)).toBe(0);
  });

  it.each([[0, 2], [2, 0], [1, 0], [1, 1]])('de %i para %i, as outras abrem o lugar exato em que ela cai', (from, to) => {
    const order = heights.map((_, i) => i).filter((i) => i !== from);
    order.splice(to, 0, from);
    let top = 0;
    for (const i of order) {
      const moved = i === from ? slotTop(heights, from, to) : slotTop(heights, i, i) + pieceShift(heights, i, from, to);
      expect(moved).toBe(top);
      top += heights[i] + PIECE_GAP;
    }
  });
});
