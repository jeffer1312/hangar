import { expect, test } from 'vitest';
import { MOVE_STAGE_HEIGHT, moveAlong, moveBelow, moveFan, moveShape } from './MoveStage';

const WIDTHS = [320, 390, 430];

test('as máquinas de baixo cabem no palco, sem cobrir a daqui nem umas às outras', () => {
  for (const width of WIDTHS) for (const count of [1, 2, 3]) {
    const spots = Array.from({ length: count }, (_, index) => moveBelow(width, count, index));
    spots.forEach(({ at, room }, index) => {
      expect(at.x + room / 2).toBeLessThanOrEqual(width);
      expect(at.x - 22).toBeGreaterThan(moveShape(width).here.x + 31);
      expect(at.y).toBeLessThan(MOVE_STAGE_HEIGHT);
      if (index) expect(at.x - room / 2).toBeGreaterThanOrEqual(spots[index - 1]!.at.x + spots[index - 1]!.room / 2);
    });
  }
});

test('cada sessão tem um lugar só dela em volta da máquina', () => {
  for (const count of [2, 3, 4, 5]) {
    const xs = Array.from({ length: count }, (_, slot) => moveFan(slot, count).x);
    expect([...new Set(xs)].sort((a, b) => a - b)).toEqual(xs);
  }
});

test('a esfera sai do lugar dela, anda pela linha e pousa na outra máquina', () => {
  const { line } = moveShape(390), rest = { x: 70, y: 60 }, end = { x: 300, y: 30 };
  expect(moveAlong(line, rest, end, 0)).toEqual(rest);
  const landed = moveAlong(line, rest, end, 1);
  expect(landed.x).toBeCloseTo(end.x);
  expect(landed.y).toBeCloseTo(end.y);
  const middle = moveAlong(line, rest, end, 0.5);
  expect(middle.x).toBeGreaterThan(line[0].x);
  expect(middle.x).toBeLessThan(line[3].x);
});
