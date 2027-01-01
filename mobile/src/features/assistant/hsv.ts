import { hexParaRgb } from '@hangar/core';

/** Matiz, saturação e brilho, de 0 a 1. */
export type Hsv = readonly [hue: number, saturation: number, value: number];

export function hsvToHex(h: number, s: number, v: number): string {
  'worklet';
  const channel = (n: number) => {
    const k = (n + h * 6) % 6;
    return Math.round((v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255).toString(16).padStart(2, '0');
  };
  return `#${channel(5)}${channel(3)}${channel(1)}`;
}

export function hexToHsv(hex: string): Hsv {
  const [r, g, b] = (hexParaRgb(hex) ?? [0, 0, 0]).map((c) => c / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  if (!d) return [0, 0, max];
  const h = max === r ? (g - b) / d : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [((h + 6) % 6) / 6, d / max, max];
}
