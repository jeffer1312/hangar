import { comAcento, hexParaRgb, themeDark, themeLight, type ThemeTokens } from '@hangar/core';

// O Neutro herda cores da base do core. A paleta nova só entra depois da escolha.

export type Paleta = 'classic' | 'neutral';
type Modo = 'dark' | 'light';

const hex = (rgb: readonly number[]) =>
  '#' + rgb.map((c) => Math.max(0, Math.min(255, Math.round(c))).toString(16).padStart(2, '0')).join('');

/** `mix` do theme.rs: anda `t` de `a` até `b`, canal a canal. */
export function misturar(a: string, b: string, t: number): string {
  const x = hexParaRgb(a);
  const y = hexParaRgb(b);
  if (!x || !y) return a;
  return hex(x.map((v, i) => v + (y[i] - v) * t));
}

const misturarRgb = (rgb: readonly number[], b: string, t: number): [number, number, number] => {
  const y = hexParaRgb(b) ?? [0, 0, 0];
  return [0, 1, 2].map((i) => Math.round(rgb[i] + (y[i] - rgb[i]) * t)) as [number, number, number];
};

export const CLASSIC = {
  dark: {
    base: '#111114', side: '#1d1d22', surface: '#26262d', bubble: '#29292f',
    primary: '#f2f1f5', secondary: '#c5c3cc', muted: '#aaa8b4',
    selection: '#303049', soft: '#30304e', action: '#a1a5fb', onAction: '#17172b', accentText: '#b8baff',
    line: '#39383f', outline: '#8b8a99', success: '#6cdb9a', warning: '#ffc270', error: '#ff9394',
  },
  light: {
    base: '#fdfcfc', side: '#f0eff1', surface: '#fdfcfc', bubble: '#eae9ef',
    primary: '#1c1b21', secondary: '#46454f', muted: '#595761',
    selection: '#e2e2f9', soft: '#e5e5fc', action: '#5256c2', onAction: '#fdfdfe', accentText: '#4a50b9',
    line: '#d4d2d9', outline: '#777581', success: '#14683c', warning: '#8f4d01', error: '#af2b32',
  },
};

/** Destaque de fábrica de cada paleta: a primeira amostra da Cor. */
export const ACENTO_PALETA: Record<Paleta, Record<Modo, string>> = {
  classic: { dark: CLASSIC.dark.action, light: CLASSIC.light.action },
  neutral: { dark: '#459bf7', light: '#0863c4' },
};

/** Primeira amostra de Cor e de Tinta do Clássico anterior à paleta grafite. */
export const CLASSIC_BEFORE = {
  accent: { dark: themeDark.accent.base, light: themeLight.accent.base },
  noTint: { dark: themeDark.bg.surface, light: themeLight.bg.surface },
};

function classicTokens(t: ThemeTokens, mode: Modo): ThemeTokens {
  const p = CLASSIC[mode];
  const rgba = (color: string, opacity: number) => `rgba(${hexParaRgb(color)!.join(',')},${opacity})`;
  return {
    ...t,
    bg: { base: p.base, surface: p.side, elevated: p.surface, hover: p.bubble },
    veuRgb: hexParaRgb(p.base)!,
    border: { subtle: p.line, default: p.line, strong: p.outline },
    fillSubtle: rgba(p.primary, 0.055),
    text: { primary: p.primary, secondary: p.secondary, muted: p.muted, inverse: p.onAction },
    accent: { base: p.action, dim: p.soft, press: misturar(p.action, '#000000', 0.1) },
    chart: [p.action, t.chart[1], t.chart[2], t.chart[3]],
    bubbleUser: p.bubble,
    glass: { ...t.glass, panelRgb: hexParaRgb(p.side)!, rgb: hexParaRgb(p.surface)!, border: p.line },
    status: { ...t.status, success: p.success, warning: p.warning, error: p.error },
    pill: {
      working: { bg: p.soft, fg: p.accentText },
      idle: { bg: rgba(p.success, 0.12), fg: p.success },
      dead: { bg: rgba(p.error, 0.12), fg: p.error },
      input: { bg: rgba(p.warning, 0.12), fg: p.warning },
    },
  };
}

// NEUTRAL_DARK / NEUTRAL_LIGHT do theme.rs, cada cor no papel do token que o core dá à Clássica.
const NEUTRO: Record<Modo, (t: ThemeTokens) => ThemeTokens> = {
  dark: (t) => ({
    ...t,
    bg: { base: '#171717', surface: '#1c1c1c', elevated: '#222222', hover: '#272727' },
    veuRgb: [23, 23, 23],
    border: { subtle: 'rgba(235,235,235,0.07)', default: 'rgba(235,235,235,0.12)', strong: 'rgba(235,235,235,0.22)' },
    fillSubtle: 'rgba(235,235,235,0.055)',
    text: { primary: '#d6d6d6', secondary: '#a0a0a0', muted: '#8a8a8a', inverse: '#171717' },
    bubbleUser: '#2b2b2b',
    glass: { ...t.glass, panelRgb: [28, 28, 28], rgb: [38, 38, 38] },
  }),
  light: (t) => ({
    ...t,
    bg: { base: '#f7f7f7', surface: '#ffffff', elevated: '#f2f2f2', hover: '#ececec' },
    veuRgb: [247, 247, 247],
    border: { subtle: 'rgba(43,43,43,0.08)', default: 'rgba(43,43,43,0.14)', strong: 'rgba(43,43,43,0.24)' },
    fillSubtle: 'rgba(43,43,43,0.055)',
    text: { primary: '#2b2b2b', secondary: '#5e5e5e', muted: '#6f6f6f', inverse: '#ffffff' },
    bubbleUser: '#e8e8e8',
    glass: { ...t.glass, panelRgb: [255, 255, 255], rgb: [255, 255, 255] },
  }),
};

/** Tintas do theme.rs (TINTS / TINTS_LIGHT); a posição 0 é "sem tinta". */
export const TINTAS: Record<Modo, readonly string[]> = {
  dark: ['', '#1d1a2e', '#2a1a1a', '#1a2a20'],
  light: ['', '#dfe2f7', '#f6dfdc', '#dcefe2'],
};
/** Amostra do "sem tinta": o fundo da barra (chrome) de cada paleta. */
export const SEM_TINTA: Record<Paleta, Record<Modo, string>> = {
  classic: { dark: CLASSIC.dark.side, light: CLASSIC.light.side },
  neutral: { dark: '#1c1c1c', light: '#f7f7f7' },
};

export interface Cores {
  paleta: Paleta;
  /** Clássico com as cores de fábrica do core, de antes da paleta grafite. */
  classicBefore?: boolean;
  acento: string | null;
  tinta: number;
  forcaTinta: number;
  /** Contraste do modo Leitura Texto (0–1); null quando a leitura em vigor não é Texto. */
  contraste: number | null;
}

export function tokensDe(fabrica: ThemeTokens, modo: Modo, c: Cores): ThemeTokens {
  const base = c.paleta === 'neutral'
    ? comAcento(NEUTRO[modo](fabrica), ACENTO_PALETA.neutral[modo])
    : c.classicBefore ? fabrica : classicTokens(fabrica, modo);
  let t = comAcento(base, c.acento);
  // `tinted` do Rust: só o fundo da janela, os painéis e o véu levam a tinta; caixas e textos não.
  const tinta = TINTAS[modo][c.tinta];
  if (tinta) {
    const f = c.forcaTinta;
    t = {
      ...t,
      bg: { ...t.bg, base: misturar(t.bg.base, tinta, f), surface: misturar(t.bg.surface, tinta, f) },
      veuRgb: misturarRgb(t.veuRgb, tinta, f),
      glass: { ...t.glass, panelRgb: misturarRgb(t.glass.panelRgb, tinta, f) },
    };
  }
  // `reading` do Rust: o texto anda para o branco (escuro) ou o preto (claro); secundário e apagado
  // num passo menor.
  if (c.contraste !== null) {
    const alvo = modo === 'dark' ? '#ffffff' : '#000000';
    const k = c.contraste;
    t = {
      ...t,
      text: {
        ...t.text,
        primary: misturar(t.text.primary, alvo, k),
        secondary: misturar(t.text.secondary, alvo, k * 0.7),
        muted: misturar(t.text.muted, alvo, k * 0.55),
      },
    };
  }
  return t;
}

function luminance(color: string) {
  const [r, g, b] = hexParaRgb(color)!.map((channel) => {
    const x = channel / 255;
    return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

// A tinta escolhida pode ser clara ou escura nos dois modos.
function actionInk(background: string) {
  const l = luminance(background) + 0.05;
  return 1.05 / l >= l / 0.05 ? '#ffffff' : '#000000';
}

function readableAccent(color: string, mode: Modo, backgrounds: string[]) {
  const dark = mode === 'dark';
  const opposite = dark ? '#ffffff' : '#000000';
  const levels = backgrounds.map(luminance);
  const edge = (dark ? Math.max(...levels) : Math.min(...levels)) + 0.05;
  for (let i = 0; i < 10; i++) {
    const ink = misturar(color, opposite, i / 10);
    const level = luminance(ink) + 0.05;
    if ((dark ? level / edge : edge / level) >= 4.5) return ink;
  }
  return opposite;
}

export function paletteColors(factory: ThemeTokens, mode: Modo, colors: Cores) {
  const tokens = tokensDe(factory, mode, colors);
  // As cores anteriores não têm os papéis da paleta grafite: as peças as pintam pelo caminho do Neutro.
  const palette: Paleta = colors.classicBefore ? 'neutral' : colors.paleta;
  const p = CLASSIC[mode];
  const accent = tokens.accent.base;
  const custom = palette === 'classic' && accent !== p.action;
  const selection = palette === 'neutral' ? tokens.accent.dim
    : custom ? misturar(tokens.bg.surface, accent, 0.1) : p.selection;
  const accentText = palette === 'neutral' ? accent
    : custom ? readableAccent(accent, mode, [tokens.bg.surface, tokens.bg.elevated, selection, tokens.bubbleUser]) : p.accentText;
  const onStatus = palette === 'neutral' ? '#ffffff' : p.onAction;
  const onAction = custom ? actionInk(accent) : onStatus;
  if (custom) {
    // A cor de pressão acompanha a tinta do botão também perto do cinza médio.
    if (actionInk(tokens.accent.press) !== onAction) tokens.accent.press = misturar(accent, '#ffffff', 0.1);
    tokens.pill.working.fg = accentText;
  }
  return { palette, tokens, selection, accentText, onAction, onStatus };
}
