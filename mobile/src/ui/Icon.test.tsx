// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { Platform } from 'react-native';
import { afterEach, describe, expect, it } from 'vitest';
import settingsPages from '@hangar/core/src/settings-pages.json';
import { Icon, isIconName, type IconName } from './Icon';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function walkSourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walkSourceFiles(full));
    else if (/\.(ts|tsx|js|jsx)$/.test(entry.name) && !/\.test\.(ts|tsx)$/.test(entry.name)) out.push(full);
  }
  return out;
}

async function render(name: IconName) {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render(createElement(Icon, { name })));
  const symbol = container.querySelector('[data-symbol]')?.getAttribute('data-symbol') ?? null;
  act(() => root.unmount());
  return { symbol, html: container.innerHTML };
}

describe('Icon', () => {
  afterEach(() => { Platform.OS = 'android'; });

  it('iOS usa o SF Symbol equivalente', async () => {
    Platform.OS = 'ios';
    expect((await render('ChevronLeft')).symbol).toBe('chevron.left');
  });

  it.each([
    { name: 'ArrowLeft', symbol: 'arrow.left' },
    { name: 'ArrowRightToLine', symbol: 'arrow.right.to.line' },
    { name: 'CornerDownLeft', symbol: 'arrow.turn.down.left' },
    { name: 'Delete', symbol: 'delete.left' },
    { name: 'OctagonX', symbol: 'xmark.octagon' },
    { name: 'ScanText', symbol: 'text.viewfinder' },
  ] satisfies { name: IconName; symbol: string }[])('iOS usa $symbol para $name do terminal', async ({ name, symbol }) => {
    Platform.OS = 'ios';
    expect((await render(name)).symbol).toBe(symbol);
  });

  it.each([
    { name: 'ListChecks', symbol: 'checklist' },
    { name: 'ChevronsDownUp', symbol: 'arrow.down.and.line.horizontal.and.arrow.up' },
  ] satisfies { name: IconName; symbol: string }[])('iOS usa $symbol para $name da lista de sessões', async ({ name, symbol }) => {
    Platform.OS = 'ios';
    expect((await render(name)).symbol).toBe(symbol);
  });

  it('iOS sem símbolo mapeado fica no Lucide', async () => {
    Platform.OS = 'ios';
    expect((await render('Bot')).symbol).toBeNull();
  });

  it('Android sempre no Lucide', async () => {
    expect((await render('ChevronLeft')).symbol).toBeNull();
  });

  it('isIconName rejeita nomes fora do mapa e chaves herdadas de Object.prototype', () => {
    expect(isIconName('ChevronLeft')).toBe(true);
    expect(isIconName('UnknownIconName')).toBe(false);
    expect(isIconName('toString')).toBe(false);
    expect(isIconName('__proto__')).toBe(false);
    expect(isIconName('constructor')).toBe(false);
  });

  it('cobre todos os ícones Lucide declarados em settings-pages.json', () => {
    const missing: string[] = [];
    for (const page of Object.values(settingsPages.pages)) {
      if (page.icon.startsWith('custom:')) continue;
      const pascal = page.icon.split('-').map((p) => p.charAt(0).toUpperCase() + p.slice(1)).join('');
      if (!isIconName(pascal)) missing.push(`${page.icon} (${pascal})`);
    }
    expect(missing).toEqual([]);
  });

  it('não importa o barrel inteiro lucide-react-native em código de produção', () => {
    const rootDir = join(__dirname, '../..');
    const files = [...walkSourceFiles(join(rootDir, 'src')), ...walkSourceFiles(join(rootDir, 'app'))];
    const barrelImport = /\bfrom\s+['"]lucide-react-native['"]|require\(\s*['"]lucide-react-native['"]\s*\)/;
    const offenders = files.filter((file) => barrelImport.test(readFileSync(file, 'utf8')));
    expect(offenders).toEqual([]);
  });
});
