// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { placeBalloon, visiblePart } from './placement';

const TOP = 59;
const BOTTOM = 818;

describe('posição do balão do tour', () => {
  it('peça fora da tela não recebe balão: abaixo da rolagem, acima dela ou numa tela ao lado', () => {
    expect(visiblePart({ x: 16, y: 1200, width: 360, height: 80 }, 393, TOP, BOTTOM)).toBeNull();
    expect(visiblePart({ x: 16, y: -90, width: 360, height: 80 }, 393, TOP, BOTTOM)).toBeNull();
    expect(visiblePart({ x: 409, y: 300, width: 360, height: 80 }, 393, TOP, BOTTOM)).toBeNull();
    expect(visiblePart({ x: 16, y: 810, width: 360, height: 80 }, 393, TOP, BOTTOM)).toBeNull();
  });

  it('peça maior que o espaço entra só com o pedaço à vista', () => {
    expect(visiblePart({ x: 16, y: 500, width: 360, height: 900 }, 393, TOP, BOTTOM)).toEqual({ x: 16, y: 500, width: 360, height: 318 });
    expect(visiblePart({ x: 16, y: 300, width: 360, height: 6 }, 393, TOP, BOTTOM)).toEqual({ x: 16, y: 300, width: 360, height: 6 });
  });

  it('o balão fica embaixo, em cima ou por cima da peça, sempre inteiro na tela', () => {
    expect(placeBalloon({ y: 100, height: 44 }, 180, TOP, BOTTOM, 12)).toEqual({ top: 156, side: 'below' });
    expect(placeBalloon({ y: 700, height: 80 }, 180, TOP, BOTTOM, 12)).toEqual({ top: 508, side: 'above' });
    const over = placeBalloon({ y: 70, height: 740 }, 180, TOP, BOTTOM, 12);
    expect(over.side).toBe('over');
    expect(over.top).toBeGreaterThanOrEqual(TOP);
    expect(over.top + 180).toBeLessThanOrEqual(BOTTOM);
  });
});
