import { expect, it } from 'vitest';
import { barPosition, videoClock } from './videoControls';

it.each([[0, '0:00'], [48.9, '0:48'], [126, '2:06'], [3723, '1:02:03'], [NaN, '0:00'], [Infinity, '0:00']])('clock %s = %s', (s, text) => {
  expect(videoClock(s)).toBe(text);
});

it('a touch on the bar becomes a time and never leaves the video', () => {
  expect(barPosition(50, 200, 120)).toBe(30);
  expect(barPosition(-10, 200, 120)).toBe(0);
  expect(barPosition(260, 200, 120)).toBe(120);
  expect(barPosition(50, 0, 120)).toBe(0);
});
