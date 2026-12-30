import { describe, it, expect, vi, beforeEach } from 'vitest';

// vi.hoisted: a fábrica do vi.mock sobe pro topo do arquivo e não enxerga const de módulo.
const { updateTheme, configure } = vi.hoisted(() => ({ updateTheme: vi.fn(), configure: vi.fn() }));
vi.mock('react-native-unistyles', async (orig) => ({
  ...(await orig<object>()), StyleSheet: { configure }, UnistylesRuntime: { updateTheme },
}));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: () => undefined,
    getNumber: () => undefined,
    getBoolean: () => undefined,
    set: vi.fn(),
    remove: vi.fn(),
  }),
}));

import { aplicarMaterial, CONVERSA_PADRAO, materialColors } from './aplicarMaterial';
import { setTabletTextScale } from '../stores/aparencia';

function contrast(ink: string, background: string) {
  const level = (hex: string) => {
    const values = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255)
      .map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.05 + values[0] * 0.2126 + values[1] * 0.7152 + values[2] * 0.0722;
  };
  const a = level(ink), b = level(background);
  return Math.max(a, b) / Math.min(a, b);
}

describe('aplicarMaterial', () => {
  beforeEach(() => updateTheme.mockClear());

  it('só reaplica o tema quando a escala do tablet muda', () => {
    try {
      setTabletTextScale(false);
      expect(updateTheme).not.toHaveBeenCalled();
      setTabletTextScale(true);
      expect(updateTheme).toHaveBeenCalledTimes(2);
      expect(updateTheme.mock.calls[0][1]({}).conversa.texto).toBeCloseTo(1.1176470588);
      setTabletTextScale(true);
      expect(updateTheme).toHaveBeenCalledTimes(2);
      setTabletTextScale(false);
      expect(updateTheme).toHaveBeenCalledTimes(4);
      expect(updateTheme.mock.calls[2][1]({}).conversa.texto).toBe(1);
    } finally {
      setTabletTextScale(false);
    }
  });

  it('multiplica o texto escolhido pelo usuário pela escala do tablet sem acumular', () => {
    const conversa = { ...CONVERSA_PADRAO, texto: 1.1 };
    const material = { panelAlpha: 0.86, surfaceAlpha: 1, acento: null, conversa };
    aplicarMaterial(material, { escalaTexto: 19 / 17 });
    aplicarMaterial(material, { escalaTexto: 19 / 17 });
    for (const [, update] of updateTheme.mock.calls) {
      const novo = update({});
      expect(novo.conversa.texto).toBeCloseTo(1.2294117647);
      expect(novo.conversa.linha).toBe(1);
      expect(novo.conversa.codigo).toBe(14);
      expect(novo.conversa.coluna).toBe(1);
    }
    expect(conversa.texto).toBe(1.1);
  });

  it('sem escala mantém o texto escolhido pelo usuário', () => {
    aplicarMaterial({ panelAlpha: 0.86, surfaceAlpha: 1, acento: null, conversa: { ...CONVERSA_PADRAO, texto: 1.1 } });
    expect(updateTheme.mock.calls[0][1]({}).conversa.texto).toBe(1.1);
  });

  it('escreve panelAlpha, surfaceAlpha e acento nos dois temas', () => {
    aplicarMaterial({ panelAlpha: 0.5, surfaceAlpha: 0.7, acento: '#ff0000' });
    expect(updateTheme).toHaveBeenCalledTimes(2);
    expect(updateTheme.mock.calls.map((c) => c[0])).toEqual(['light', 'dark']);
    const novo = updateTheme.mock.calls[0][1]({ tokens: { accent: { base: '#000' } }, panelAlpha: 1, surfaceAlpha: 1 });
    expect(novo.panelAlpha).toBe(0.5);
    expect(novo.surfaceAlpha).toBe(0.7);
    expect(novo.tokens.accent.base).toBe('#ff0000');
  });

  it('reduzir transparência cola os dois alphas em 1', () => {
    aplicarMaterial({ panelAlpha: 0.4, surfaceAlpha: 0.3, acento: null }, { reduzir: true });
    const novo = updateTheme.mock.calls[0][1]({ tokens: null, panelAlpha: 0, surfaceAlpha: 0 });
    expect(novo.panelAlpha).toBe(1);
    expect(novo.surfaceAlpha).toBe(1);
  });

  it('a primeira tela já usa o Clássico e alternar para o Neutro preserva as cores herdadas dele', async () => {
    await import('./unistyles');
    const { themes, settings } = configure.mock.calls[0][0];
    expect(settings.adaptiveThemes).toBe(true);
    expect(themes.light).toMatchObject({
      palette: 'classic', tokens: { bg: { base: '#fdfcfc', surface: '#f0eff1' }, accent: { base: '#5256c2' } },
      ink: { onAction: '#fdfdfe', onAccent: '#ffffff' }, selection: '#e2e2f9', accentText: '#4a50b9',
    });
    expect(themes.dark).toMatchObject({
      palette: 'classic', tokens: { bg: { base: '#111114', surface: '#1d1d22' }, accent: { base: '#a1a5fb' } },
      ink: { onAction: '#17172b', onAccent: '#ffffff' }, selection: '#303049', accentText: '#b8baff',
    });
    const material = { panelAlpha: 0.86, surfaceAlpha: 1, acento: null };
    aplicarMaterial({ ...material, paleta: 'neutral' });
    const light = updateTheme.mock.calls[0][1](themes.light);
    const dark = updateTheme.mock.calls[1][1](themes.dark);
    expect(light).toMatchObject({
      palette: 'neutral', tokens: { bg: { base: '#f7f7f7' }, accent: { base: '#0863c4' }, status: { warning: '#7a5408' } },
      ink: { onAction: '#ffffff', onAccent: '#ffffff' },
    });
    expect(dark).toMatchObject({
      palette: 'neutral', tokens: { bg: { base: '#171717' }, accent: { base: '#459bf7' }, status: { error: '#ff453a' } },
      ink: { onAction: '#ffffff', onAccent: '#ffffff' },
    });
    aplicarMaterial(material);
    expect(updateTheme.mock.calls[2][1](light).tokens).toEqual(themes.light.tokens);
    expect(updateTheme.mock.calls[3][1](dark).tokens).toEqual(themes.dark.tokens);
  });

  it.each([['light', '#f8f6f2'], ['dark', '#100e11']] as const)('o Clássico %s recolorido mantém o fundo anterior com o destaque da pessoa', (mode, base) => {
    const { tokens, accentText } = materialColors(mode, { acento: '#2f9e5b', classicBefore: true });
    expect(tokens.bg.base).toBe(base);
    expect(tokens.accent.base).toBe('#2f9e5b');
    expect(accentText).toBe('#2f9e5b');
  });

  it.each(['light', 'dark'] as const)('Clássico %s mantém contraste nas perguntas, inclusive com destaque manual', mode => {
    for (const acento of [null, '#171010', '#efefef', '#7a55d6', '#777777']) {
      const { tokens, ink, selection, accentText } = materialColors(mode, { acento });
      if (acento) expect(tokens.accent.base).toBe(acento);
      expect(ink.onAccent).toBe('#ffffff');
      expect(contrast(ink.onAction, tokens.accent.base)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(ink.onAction, tokens.accent.press)).toBeGreaterThanOrEqual(4.5);
      for (const bg of [tokens.bg.base, tokens.bg.surface, tokens.bg.elevated, selection, tokens.bubbleUser]) {
        for (const color of [tokens.text.primary, tokens.text.secondary, tokens.text.muted, accentText]) {
          expect(contrast(color, bg), `${color} / ${bg}`).toBeGreaterThanOrEqual(4.5);
        }
      }
      expect(contrast(tokens.border.strong, tokens.bg.surface)).toBeGreaterThanOrEqual(3);
    }
  });
});
