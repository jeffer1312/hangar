import type { IconName } from '../../ui/Icon';

/** A cor de cada área das Configurações, a mesma do desktop: c1 é o tom claro, c2 o escuro. */
export const SETTINGS_AREAS = {
  graphite: { c1: '#5B5F66', c2: '#2A2C31' },
  violet: { c1: '#A29BFF', c2: '#5B45D9' },
  teal: { c1: '#46D3BF', c2: '#11807F' },
  amber: { c1: '#F7B955', c2: '#DE6A26' },
  blue: { c1: '#62A8FF', c2: '#2D63E0' },
  rose: { c1: '#FF8DA8', c2: '#D8436B' },
  green: { c1: '#5FD68A', c2: '#1F9A55' },
  sky: { c1: '#5ED0F2', c2: '#1A8FC4' },
  lime: { c1: '#D4E45A', c2: '#8FA51C' },
} as const;
export type SettingsArea = keyof typeof SETTINGS_AREAS;

/** Símbolos próprios do Hangar, desenhados em SVG; o resto é Lucide. */
export type CustomGlyph = 'memory' | 'integrations' | 'hangar' | 'assistant';
export type SettingsGlyphName = IconName | CustomGlyph;
export const isCustomGlyph = (g: SettingsGlyphName): g is CustomGlyph => g === 'memory' || g === 'integrations' || g === 'hangar' || g === 'assistant';

// Área e símbolo de cada página, os mesmos do desktop (settings.rs). orchestration_history só existe no celular.
export const SETTINGS_PAGES = {
  general: { area: 'graphite', glyph: 'Settings' },
  appearance: { area: 'rose', glyph: 'Palette' },
  sessions: { area: 'sky', glyph: 'MessagesSquare' },
  assistant: { area: 'violet', glyph: 'assistant' },
  connect: { area: 'blue', glyph: 'RadioTower' },
  updates: { area: 'blue', glyph: 'CircleArrowDown' },
  manual: { area: 'graphite', glyph: 'BookOpen' },
  about: { area: 'graphite', glyph: 'hangar' },
  scheduled: { area: 'sky', glyph: 'CalendarClock' },
  memory: { area: 'teal', glyph: 'memory' },
  diary: { area: 'teal', glyph: 'NotebookPen' },
  servers: { area: 'blue', glyph: 'Server' },
  status: { area: 'green', glyph: 'Activity' },
  sync: { area: 'teal', glyph: 'RefreshCw' },
  guests: { area: 'blue', glyph: 'Users' },
  company: { area: 'blue', glyph: 'Building2' },
  webhooks: { area: 'amber', glyph: 'Webhook' },
  shared_config: { area: 'teal', glyph: 'Share2' },
  accounts: { area: 'green', glyph: 'UserRound' },
  limit_switch: { area: 'green', glyph: 'Repeat' },
  plugins: { area: 'amber', glyph: 'Puzzle' },
  integrations: { area: 'amber', glyph: 'integrations' },
  api_keys: { area: 'rose', glyph: 'KeyRound' },
  vault: { area: 'rose', glyph: 'LockKeyhole' },
  whatsapp: { area: 'green', glyph: 'MessageCircle' },
  resource_catalog: { area: 'amber', glyph: 'Boxes' },
  orchestration: { area: 'violet', glyph: 'Workflow' },
  orchestration_history: { area: 'violet', glyph: 'History' },
  harnesses: { area: 'violet', glyph: 'SquareTerminal' },
  voice: { area: 'violet', glyph: 'Mic' },
  jev: { area: 'violet', glyph: 'Zap' },
  notifications: { area: 'rose', glyph: 'Bell' },
  shortcuts: { area: 'sky', glyph: 'Keyboard' },
  attachments: { area: 'sky', glyph: 'Paperclip' },
  worktrees: { area: 'sky', glyph: 'GitBranch' },
  placement: { area: 'sky', glyph: 'PanelsTopLeft' },
  advanced: { area: 'graphite', glyph: 'SlidersHorizontal' },
} as const satisfies Record<string, { area: SettingsArea; glyph: SettingsGlyphName }>;
export type SettingsPageId = keyof typeof SETTINGS_PAGES;

/**
 * Cor do símbolo na lista: o tom claro no escuro e o escuro no claro, para contrastar com o fundo.
 * O c1 do grafite some no fundo escuro, por isso o cinza mais claro.
 */
export function settingsListColor(area: SettingsArea, dark: boolean): string {
  if (!dark) return SETTINGS_AREAS[area].c2;
  return area === 'graphite' ? '#b3b7bf' : SETTINGS_AREAS[area].c1;
}
