// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { blendDots, DOT, DOTS, ORB_BOX, orbColors, orbSkin, VOICE_ORB_TONES, voiceOrbDots, voiceOrbPaths, type VoiceOrbForm } from './voiceOrbFrame';

const FORMS: VoiceOrbForm[] = ['spin', 'idle', 'think', 'act', 'listen', 'speak', 'ok', 'warn', 'mute'];
const circles = (paths: string[]) => paths.join('').match(/a[^a]+a/g)?.length ?? 0;
const reach = (dots: number[]) => Math.max(...Array.from({ length: DOTS }, (_, i) => Math.hypot(dots[i * DOT], dots[i * DOT + 1])));

// Pontos lidos do desenho aprovado: índice, x, y, raio, opacidade e quanto puxa para a cor clara.
const APPROVED: [VoiceOrbForm, number[][]][] = [
  ['idle', [[0, 53.4302, 27.5185, 2.551, 0.5926, 0.1141], [64, -15.1183, 6.9948, 3.657, 0.9848, 0.4806], [103, -42.469, 7.2423, 1.8322, 0.3378, 0.0114]]],
  ['think', [[0, 29.2084, 15.8647, 1.4433, 0.2163, 0.1168], [37, -3.9247, 9.1132, 2.2861, 0.6027, 0.5011], [103, 7.926, -42.3502, 2.1307, 0.5021, 0.3179]]],
  ['listen', [[0, 40.6979, 0, 3.0684, 1, 0.2983], [37, -47.6277, 25.4575, 4.511, 1, 0.6829], [90, -16.4212, 22.6018, 2.1, 0.5, 0]]],
  ['speak', [[0, -64.9728, 27.3322, 2.9, 1, 0.35], [64, -48.7296, -8.3783, 2.9, 1, 0.7136], [103, 0, -48.26, 2.9, 1, 0.35]]],
  ['ok', [[0, -46.624, 2.7072, 3.2, 1, 0.5], [90, 32.118, -18.4121, 3.2, 1, 0.5]]],
  ['warn', [[0, -7.6994, -57.152, 3.3, 1, 0.5], [90, -5.8886, 48.0048, 3.2, 1, 0.5]]],
];

describe('formas da orbe da voz', () => {
  it.each(APPROVED)('%s: os pontos do desenho aprovado', (form, points) => {
    const dots = voiceOrbDots(form, 1.7, 0.3, 0.7042652364374137);
    for (const [i, ...want] of points) want.forEach((value, field) => expect(dots[i * DOT + field], `ponto ${i}, campo ${field}`).toBeCloseTo(value, 3));
  });

  it.each(FORMS)('%s: os mesmos pontos de todas, dentro da caixa e cada um num tom', (form) => {
    for (const [sec, level] of [[0, 0], [2.4, 0.5], [7.1, 1]]) {
      const dots = voiceOrbDots(form, sec, 0.3, level);
      expect(dots).toHaveLength(DOTS * DOT);
      expect(dots.every(Number.isFinite)).toBe(true);
      expect(reach(dots)).toBeLessThan(ORB_BOX);
      const paths = voiceOrbPaths(dots);
      expect(paths).toHaveLength(VOICE_ORB_TONES.length);
      expect(circles(paths)).toBe(DOTS);
    }
  });

  it.each(['idle', 'ok', 'warn', 'mute'] as const)('%s fica parada depois da troca', (form) => {
    expect(voiceOrbDots(form, 9, 5, 1)).toEqual(voiceOrbDots(form, 1, 5, 0));
  });

  it('ouvindo e falando crescem com o volume', () => {
    for (const form of ['listen', 'speak'] as const) expect(reach(voiceOrbDots(form, 1.7, 1, 1))).toBeGreaterThan(reach(voiceOrbDots(form, 1.7, 1, 0)) + 5);
  });

  it('a troca parte do desenho anterior e chega no novo', () => {
    const [from, to] = [voiceOrbDots('idle', 1, 1, 0), voiceOrbDots('ok', 1, 1, 0)];
    expect(blendDots(from, to, 0)).toEqual(from);
    blendDots(from, to, 1).forEach((value, i) => expect(value).toBeCloseTo(to[i], 6));
  });

  it('formas da mesma cor dividem a pele; o brilho muda ao agir e quase some no mudo', () => {
    expect(new Set((['spin', 'idle', 'think', 'speak'] as const).map(orbSkin)).size).toBe(1);
    const glow = (form: VoiceOrbForm) => orbColors(orbSkin(form), true).glow;
    expect(glow('act')).toBeGreaterThan(glow('idle'));
    expect(glow('mute')).toBeLessThan(glow('idle') / 2);
    expect(orbColors('ok', true).low).not.toBe(orbColors('ok', false).low);
  });
});
