import { StyleSheet } from 'react-native-unistyles';
import { themeBase } from '@hangar/core';
import { prefs } from '../stores/prefs';
import { CONVERSA_PADRAO, materialColors, type Conversa } from './aplicarMaterial';
import { readClassicBefore } from './classicBefore';
import { MONO, RADIUS, SPACE, TEXT, TYPE, WEIGHT } from './scale';

// Lê o MMKV cru, e não o store de aparência: este módulo é o primeiro import do _layout e precisa
// rodar antes de qualquer coisa tocar o UnistylesRuntime — o store importa `aplicarMaterial`, que
// mexe no runtime. Sem semear daqui, tudo pintava com alpha de fábrica até o primeiro
// `aplicarMaterial()`, e a tela abria com um piscão de opacidade errada.
const savedNumber = (chave: string, padrao: number, minimum = 0, maximum = 1) => {
  const v = prefs.getNumber(chave);
  return typeof v === 'number' && Number.isFinite(v) ? Math.max(minimum, Math.min(maximum, v)) : padrao;
};

const saved = {
  paleta: prefs.getString('aparencia.paleta') === 'neutral' ? 'neutral' : 'classic',
  classicBefore: readClassicBefore(),
  acento: prefs.getString('aparencia.acento') ?? null,
  tinta: savedNumber('aparencia.tinta', 0, 0, 3),
  forcaTinta: savedNumber('aparencia.forcaTinta', 0.4, 0.05),
} as const;

const mk = (colors: ReturnType<typeof materialColors>) => ({
  ...colors,
  // A JetBrains Mono do core não vem embutida no app: sem trocar, código cai na fonte proporcional.
  base: {
    ...themeBase,
    fontMono: MONO,
    // Escala do celular um ponto acima da do desktop: corpo 17 é o padrão de leitura do iPhone.
    text: TEXT,
    space: SPACE,
    radius: RADIUS,
    weight: WEIGHT,
  },
  type: TYPE,
  panelAlpha: savedNumber('aparencia.panelAlpha', colors.tokens.glass.panelAlpha, 0.3),
  surfaceAlpha: savedNumber('aparencia.surfaceAlpha', 1),
  // O valor salvo chega no primeiro `aplicarMaterial()` do _layout, antes da primeira tela.
  conversa: CONVERSA_PADRAO as Conversa,
});

const appThemes = { light: mk(materialColors('light', saved)), dark: mk(materialColors('dark', saved)) };

type AppThemes = typeof appThemes;

declare module 'react-native-unistyles' {
  export interface UnistylesThemes extends AppThemes {}
}

StyleSheet.configure({ themes: appThemes, settings: { adaptiveThemes: true } });
