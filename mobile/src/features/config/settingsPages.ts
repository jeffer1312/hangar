import settingsJson from '@hangar/core/src/settings-pages.json';
import { isIconName, type IconName } from '../../ui/Icon';

// Áreas e páginas vêm de settings-pages.json, a mesma fonte do desktop.
export type SettingsArea = keyof typeof settingsJson.areas;
export const SETTINGS_AREAS: Record<SettingsArea, { c1: string; c2: string; list_dark: string }> = settingsJson.areas;

/** Símbolos próprios do Hangar, desenhados em SVG; o resto é Lucide. */
export const CUSTOM_GLYPHS = ['memory', 'integrations', 'assistant', 'hangar'] as const;
export type CustomGlyph = (typeof CUSTOM_GLYPHS)[number];
export type SettingsGlyphName = IconName | CustomGlyph;
export const isCustomGlyph = (g: string): g is CustomGlyph => (CUSTOM_GLYPHS as readonly string[]).includes(g);

// Só o celular tem o histórico da orquestração como página própria; fica na área da orquestração.
export const MOBILE_ONLY_PAGES = { orchestration_history: { area: 'violet', icon: 'history' } };

export type SettingsPageId = keyof typeof settingsJson.pages | keyof typeof MOBILE_ONLY_PAGES;
export type SettingsPage = { area: SettingsArea; glyph: SettingsGlyphName };

// O JSON usa o nome do Lucide em kebab-case ("building-2") ou "custom:<nome>"; o pacote do RN usa PascalCase.
export function resolveGlyph(icon: string): SettingsGlyphName | null {
  const custom = icon.startsWith('custom:') ? icon.slice('custom:'.length) : null;
  if (custom !== null) return isCustomGlyph(custom) ? custom : null;
  const lucide = icon.split('-').map((part) => part.charAt(0).toUpperCase() + part.slice(1)).join('');
  return isIconName(lucide) ? lucide : null;
}

function glyphOf(icon: string): SettingsGlyphName {
  const glyph = resolveGlyph(icon);
  if (glyph !== null) return glyph;
  console.warn('settings-pages.json: símbolo desconhecido', icon);
  return 'CircleAlert';
}

function areaOf(area: string): SettingsArea {
  if (area in SETTINGS_AREAS) return area as SettingsArea;
  console.warn('settings-pages.json: área desconhecida', area);
  return 'graphite';
}

export const SETTINGS_PAGES = Object.fromEntries(
  Object.entries({ ...settingsJson.pages, ...MOBILE_ONLY_PAGES }).map(([id, p]) => [id, { area: areaOf(p.area), glyph: glyphOf(p.icon) }]),
) as Record<SettingsPageId, SettingsPage>;

/** Cor do símbolo na lista: `list_dark` no tema escuro e o tom escuro da área no claro, para contrastar com o fundo. */
export function settingsListColor(area: SettingsArea, dark: boolean): string {
  return dark ? SETTINGS_AREAS[area].list_dark : SETTINGS_AREAS[area].c2;
}
