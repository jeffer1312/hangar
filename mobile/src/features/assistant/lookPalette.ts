import { useMemo } from 'react';
import { useUnistyles } from 'react-native-unistyles';
import { assistantLookColors, assistantLookLink, themeDark, themeLight, type AssistantLook } from '@hangar/core';
import { withAlpha } from '../config/colors';
import type { Palette } from './AssistantPageParts';

/** As cores das peças pela Aparência. */
export function useLookPalette({ accent, surface }: Pick<AssistantLook, 'accent' | 'surface'>): Palette {
  const { theme, rt } = useUnistyles();
  const appTone = rt.themeName === 'light' ? 'light' : 'dark';
  const tone = surface === 'auto' ? appTone : surface;
  return useMemo(() => {
    const c = assistantLookColors(accent, tone);
    // Peça clara no app escuro, ou o contrário: o verde e o vermelho também precisam ser os do fundo dela.
    const base = tone === appTone ? theme.tokens : tone === 'dark' ? themeDark : themeLight;
    const over = (a: number) => withAlpha(c.text, a);
    const link = assistantLookLink(accent, tone);
    return {
      s1: c.background, s2: over(0.06), s3: over(0.1), canvas: over(0.05), line: withAlpha(c.muted, 0.26), line2: c.border, ink: c.text, sub: c.muted, ter: c.muted,
      acc: c.button, acc2: link, onAcc: c.buttonText, ok: base.status.success, warn: c.warning, danger: base.status.error,
      accA: (a) => withAlpha(c.button, a), accentText: link,
      // O Markdown escreve o código entre crases com `accent.base` sobre `accent.dim`, e a cor do botão não se lê como letra.
      tokens: { ...base, text: { ...base.text, primary: c.text, secondary: c.muted, muted: c.muted }, accent: { ...base.accent, base: c.text, dim: withAlpha(c.button, 0.14) } },
    };
  }, [accent, tone, appTone, theme.tokens]);
}
