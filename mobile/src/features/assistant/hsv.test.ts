import { expect, it } from 'vitest';
import { hexToHsv, hsvToHex } from './hsv';

it.each(['#000000', '#ffffff', '#777777', '#ff0000', '#00ff00', '#0000ff', '#7c87e8', '#ff7a59', '#2ec4b6', '#f0b429', '#e86aa6'])('%s vai e volta igual', (color) => {
  expect(hsvToHex(...hexToHsv(color))).toBe(color);
});
