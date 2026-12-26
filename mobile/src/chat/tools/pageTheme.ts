import type { ThemeTokens } from '@hangar/core';
import { insertInHead } from './pageViewport';

// Nome da variável da página → token do app (o mesmo mapa da PWA). As fontes são as que o app usa: a do sistema e,
// no código, a mono do tema do app.
export const tokenVars = (t: ThemeTokens, fontMono: string): Record<string, string> => ({
  '--font-sans': 'system-ui, -apple-system, sans-serif', '--font-mono': `${fontMono}, ui-monospace, monospace`,
  '--background': t.bg.base, '--foreground': t.text.primary, '--muted-foreground': t.text.muted, '--surface': t.bg.surface,
  '--border': t.border.default, '--accent': t.accent.base, '--accent-foreground': t.text.inverse,
  '--danger': t.status.error, '--warning': t.status.warning, '--success': t.status.success,
  '--code-background': t.bg.base, '--chart-1': t.chart[0], '--chart-2': t.chart[1], '--chart-3': t.chart[2],
  '--chart-4': t.chart[3],
});

// O arquivo escrito para a conversa pinta o texto com `var(--foreground)` e conta com o app para dar a cor e o fundo.
// Quem define a própria `--foreground` leva as cores consigo.
export const usesAppTheme = (html: string) => /var\(\s*--foreground\b/.test(html) && !/--foreground\s*:/.test(html);

// As cores que o app não tem, os nomes derivados e a base são os que o servidor põe na página publicada
// (`crates/hangar-pages/src/theme.rs`); aqui o arquivo abre sozinho, então o fundo é pintado e a margem é de tela inteira.
const SCHEME = {
  dark: '--info:#5b9cf5;--chart-5:#fb7185;--chart-6:#a3e635;--destructive-foreground:#100e11;--warning-foreground:#100e11;'
    + '--success-foreground:#100e11;--info-foreground:#100e11;',
  light: '--info:#2f6fd6;--chart-5:#e11d48;--chart-6:#65a30d;--destructive-foreground:#ffffff;--warning-foreground:#ffffff;'
    + '--success-foreground:#ffffff;--info-foreground:#ffffff;',
};
const DERIVED = ':where(:root){--radius:10px;--card:var(--surface);--card-foreground:var(--foreground);'
  + '--muted:color-mix(in srgb,var(--foreground) 7%,var(--surface));--popover:var(--surface);--popover-foreground:var(--foreground);'
  + '--secondary:var(--muted);--secondary-foreground:var(--foreground);--input:var(--border);--ring:var(--accent);'
  + '--primary:var(--accent);--primary-foreground:var(--accent-foreground);--destructive:var(--danger);--code-foreground:var(--foreground);'
  + '--accent-surface:color-mix(in srgb,var(--accent) 14%,transparent);--accent-surface-foreground:var(--foreground);'
  + '--destructive-surface:color-mix(in srgb,var(--danger) 14%,transparent);--warning-surface:color-mix(in srgb,var(--warning) 14%,transparent)}';
const BASE = 'html{background:var(--background);color:var(--foreground);font:14px/1.5 var(--font-sans);padding:12px 16px;box-sizing:border-box}body{margin:0}';

export function withAppTheme(html: string, scheme: 'dark' | 'light', vars: Record<string, string>): string {
  const own = Object.entries(vars).map(([k, v]) => `${k}:${v}`).join(';');
  return insertInHead(html, `<style>:root{color-scheme:${scheme};${SCHEME[scheme]}${own}}${DERIVED}${BASE}</style>`);
}
