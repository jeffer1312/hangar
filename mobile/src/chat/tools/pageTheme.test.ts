import { describe, expect, it } from 'vitest';
import { usesAppTheme, withAppTheme } from './pageTheme';

const page = '<!doctype html><html lang="pt-BR"><meta charset="utf-8"><style>body{color:var(--foreground,#ddd)}</style><p>oi</p>';

describe('tema do app no arquivo .html', () => {
  it('só entra no arquivo que conta com a cor do app', () => {
    expect(usesAppTheme(page)).toBe(true);
    expect(usesAppTheme('<style>:root{--foreground:#111}body{color:var(--foreground)}</style>')).toBe(false);
    expect(usesAppTheme('<style>body{color:#ddd;background:#000}</style>')).toBe(false);
  });

  it('vem antes do estilo da página, que continua vencendo', () => {
    const out = withAppTheme(page, 'light', { '--foreground': '#123456', '--background': '#fefefe' });
    expect(out.startsWith('<!doctype html><html lang="pt-BR"><head><style>')).toBe(true);
    expect(out).toContain('color-scheme:light;');
    expect(out).toContain('--foreground:#123456;--background:#fefefe}');
    // Cor que o app não tem: vem do padrão do esquema, como na página publicada.
    expect(out).toMatch(/--chart-6:#[0-9a-f]{6}/);
    expect(out).toContain('background:var(--background)');
    expect(out.indexOf('--foreground:#123456')).toBeLessThan(out.indexOf('body{color:var(--foreground,#ddd)}'));
  });
});
