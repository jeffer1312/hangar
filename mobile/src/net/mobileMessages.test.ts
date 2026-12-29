// @vitest-environment node
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { describe, expect, test, vi } from 'vitest';

const require = createRequire(import.meta.url);
const { generateMobileMessages } = require('../../scripts/build-mobile-messages.cjs') as {
  generateMobileMessages: (messagesDir?: string, outputDir?: string) => { pt: string; en: string };
};
const { createMobileMessages } = require('../../scripts/mobileMessagesRuntime.js') as {
  createMobileMessages: (opts: {
    getLocale: () => string;
    loadLocale: (locale: 'pt' | 'en') => string;
  }) => Record<string, unknown>;
};

describe('build-mobile-messages', () => {
  test('gera JSON-em-string para pt e en com fallback para en, sem $schema e idempotente', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'hangar-mobile-i18n-'));
    try {
      const messagesDir = path.join(dir, 'messages');
      const outputDir = path.join(dir, 'out');
      mkdirSync(messagesDir, { recursive: true });
      mkdirSync(outputDir, { recursive: true });
      writeFileSync(path.join(messagesDir, 'en.json'), JSON.stringify({
        $schema: 'https://inlang.com/schema',
        hello: 'Hello {name}',
        only_en: 'English fallback',
      }));
      writeFileSync(path.join(messagesDir, 'pt.json'), JSON.stringify({
        $schema: 'https://inlang.com/schema',
        hello: 'Olá {name}',
      }));

      const first = generateMobileMessages(messagesDir, outputDir);
      const ptDict = JSON.parse(JSON.parse(readFileSync(first.pt, 'utf8')));
      const enDict = JSON.parse(JSON.parse(readFileSync(first.en, 'utf8')));
      expect(ptDict).toEqual({ hello: 'Olá {name}', only_en: 'English fallback' });
      expect(enDict).toEqual({ hello: 'Hello {name}', only_en: 'English fallback' });
      expect('$schema' in ptDict).toBe(false);

      const mtimeBefore = statSync(first.pt).mtimeMs;
      generateMobileMessages(messagesDir, outputDir);
      expect(statSync(first.pt).mtimeMs).toBe(mtimeBefore);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('falha alto se aparecer sintaxe complexa não suportada nas mensagens', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'hangar-mobile-i18n-bad-'));
    try {
      writeFileSync(path.join(dir, 'en.json'), JSON.stringify({ bad: '{n, plural, one {a} other {b}}' }));
      writeFileSync(path.join(dir, 'pt.json'), JSON.stringify({ bad: 'ok' }));
      expect(() => generateMobileMessages(dir, dir)).toThrow(/sintaxe complexa/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('compila o catálogo real do repositório sem erro', () => {
    const outDir = mkdtempSync(path.join(tmpdir(), 'hangar-mobile-i18n-real-'));
    try {
      const files = generateMobileMessages(undefined, outDir);
      const pt = JSON.parse(JSON.parse(readFileSync(files.pt, 'utf8')));
      const en = JSON.parse(JSON.parse(readFileSync(files.en, 'utf8')));
      expect(pt.comum_voltar).toBeTypeOf('string');
      expect(en.comum_voltar).toBeTypeOf('string');
      expect(Object.keys(pt).length).toBeGreaterThan(1000);
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  });
});

describe('mobileMessagesRuntime', () => {
  test('carrega só o idioma ativo, formata parâmetros e preserva compatibilidade de import/Promise/tr', async () => {
    let locale = 'pt';
    const loadLocale = vi.fn((lang: 'pt' | 'en') =>
      JSON.stringify(lang === 'pt'
        ? { simples: 'Voltar', saudacao: 'Olá {nome}, {n} itens' }
        : { simples: 'Back', saudacao: 'Hello {nome}, {n} items' }));
    const m = createMobileMessages({ getLocale: () => locale, loadLocale });

    // Compatibilidade com _interopRequireWildcard (import * as m) e import { m }.
    expect(m.__esModule).toBe(true);
    expect(m.m).toBe(m);
    expect(m.default).toBe(m);
    // Não pode parecer thenable (await import(...) travaria se .then retornasse função).
    expect(m.then).toBeUndefined();
    expect(await Promise.resolve(m)).toBe(m);

    // Só o idioma ativo (pt) é carregado.
    expect((m.simples as () => string)()).toBe('Voltar');
    expect((m.saudacao as (p: { nome: string; n: number }) => string)({ nome: 'Ana', n: 3 })).toBe('Olá Ana, 3 itens');
    expect((m.saudacao as () => string)()).toBe('Olá undefined, undefined itens');
    expect(loadLocale).toHaveBeenCalledTimes(1);
    expect(loadLocale).toHaveBeenCalledWith('pt');

    // Chave inexistente volta undefined (contrato do tr() em harnesses.tsx).
    expect(m.chave_que_nao_existe).toBeUndefined();

    // Override de locale explícito e troca dinâmica de idioma.
    expect((m.simples as (i?: object, o?: { locale: string }) => string)({}, { locale: 'en' })).toBe('Back');
    expect(loadLocale).toHaveBeenCalledTimes(2);
    expect(loadLocale).toHaveBeenCalledWith('en');

    const held = m.simples as () => string;
    locale = 'en';
    expect(held()).toBe('Back');
  });
});
