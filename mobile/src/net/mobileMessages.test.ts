// @vitest-environment node
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { getLocale, overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';
import { afterAll, beforeAll, beforeEach, describe, expect, test, vi } from 'vitest';
import { prefs } from '../stores/prefs';
import { bootstrapLocale } from './bootstrapLocale';

const device = vi.hoisted(() => ({
  getLocales: vi.fn(() => [{ languageCode: 'pt' }]),
  listeners: [] as ((state: string) => void)[],
}));
vi.mock('expo-localization', () => ({ getLocales: device.getLocales }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  AppState: { currentState: 'active', addEventListener: (_event: string, listener: (state: string) => void) => {
    device.listeners.push(listener);
    return { remove: () => {} };
  } },
}));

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

      // Carimba mtime passado fixo: uma reescrita indevida mudaria o timestamp mesmo dentro do mesmo tick.
      utimesSync(first.pt, 1000, 1000);
      generateMobileMessages(messagesDir, outputDir);
      expect(statSync(first.pt).mtimeMs).toBe(1_000_000);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('falha alto se aparecer sintaxe complexa ou chave reservada nas mensagens', () => {
    const dir = mkdtempSync(path.join(tmpdir(), 'hangar-mobile-i18n-bad-'));
    try {
      writeFileSync(path.join(dir, 'en.json'), JSON.stringify({ bad: '{n, plural, one {a} other {b}}' }));
      writeFileSync(path.join(dir, 'pt.json'), JSON.stringify({ bad: 'ok' }));
      expect(() => generateMobileMessages(dir, dir)).toThrow(/sintaxe complexa/);

      writeFileSync(path.join(dir, 'en.json'), JSON.stringify({ then: 'reserved' }));
      writeFileSync(path.join(dir, 'pt.json'), JSON.stringify({ then: 'reservado' }));
      expect(() => generateMobileMessages(dir, dir)).toThrow(/chave não suportada/);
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
  test('carrega só o idioma ativo, formata parâmetros, acompanha troca de getLocale e não cai em Object.prototype ou thenable', async () => {
    const runtime = { getLocale: () => 'pt' };
    const loadLocale = vi.fn((lang: 'pt' | 'en') =>
      JSON.stringify(lang === 'pt'
        ? { simples: 'Voltar', saudacao: 'Olá {nome}, {n} itens' }
        : { simples: 'Back', saudacao: 'Hello {nome}, {n} items' }));
    const m = createMobileMessages({ getLocale: () => runtime.getLocale(), loadLocale });

    // Checar `.then` antes de qualquer mensagem não pode disparar parse nem parecer Promise.
    expect(m.then).toBeUndefined();
    expect(await Promise.resolve(m)).toBe(m);
    expect(loadLocale).not.toHaveBeenCalled();

    // Compatibilidade com _interopRequireWildcard (import * as m), import { m } e descriptors.
    expect(m.__esModule).toBe(true);
    expect(m.m).toBe(m);
    expect(m.default).toBe(m);
    expect(Object.getOwnPropertyDescriptor(m, 'm')?.value).toBe(m);
    expect(Object.getOwnPropertyDescriptor(m, 'default')?.value).toBe(m);

    // Só o idioma ativo (pt) é carregado.
    expect((m.simples as () => string)()).toBe('Voltar');
    expect((m.saudacao as (p: { nome: string; n: number }) => string)({ nome: 'Ana', n: 3 })).toBe('Olá Ana, 3 itens');
    expect((m.saudacao as () => string)()).toBe('Olá undefined, undefined itens');
    expect(loadLocale).toHaveBeenCalledTimes(1);
    expect(loadLocale).toHaveBeenCalledWith('pt');

    // Chaves inexistentes e propriedades de Object.prototype voltam undefined (contrato do tr() em harnesses.tsx).
    expect(m.chave_que_nao_existe).toBeUndefined();
    expect(m.toString).toBeUndefined();
    expect(m.constructor).toBeUndefined();

    // Reatribuição posterior de runtime.getLocale (como overwriteGetLocale faz) reflete imediatamente.
    const held = m.simples as () => string;
    runtime.getLocale = () => 'en';
    expect(held()).toBe('Back');
    expect(loadLocale).toHaveBeenCalledTimes(2);
    expect(loadLocale).toHaveBeenCalledWith('en');
  });

  test('pegar a mensagem não consulta o idioma com o dicionário carregado, e chave de um idioma só segue o idioma em uso', () => {
    let locale = 'en';
    const readLocale = vi.fn(() => locale);
    const loadLocale = vi.fn((lang: 'pt' | 'en') =>
      JSON.stringify(lang === 'pt' ? { voltar: 'Voltar', sair: 'Sair', so_pt: 'Só aqui' } : { voltar: 'Back', sair: 'Leave' }));
    const m = createMobileMessages({ getLocale: readLocale, loadLocale });

    const held = [m.voltar, m.sair, m.voltar] as (() => string)[];
    expect(readLocale).toHaveBeenCalledTimes(1);
    expect(held.map((message) => message())).toEqual(['Back', 'Leave', 'Back']);
    expect(readLocale).toHaveBeenCalledTimes(4);
    expect(m.so_pt).toBeUndefined();
    expect(loadLocale.mock.calls).toEqual([['en']]);

    locale = 'pt';
    expect((m.so_pt as () => string)()).toBe('Só aqui');
    expect(held[0]()).toBe('Voltar');
    expect(loadLocale.mock.calls).toEqual([['en'], ['pt']]);
  });
});

describe('idioma do aparelho', () => {
  const originalGetLocale = getLocale;
  const appState = (state: string) => device.listeners.forEach((listener) => listener(state));
  const messages = () => createMobileMessages({
    getLocale: () => getLocale(),
    loadLocale: (lang) => JSON.stringify(lang === 'pt' ? { voltar: 'Voltar', sair: 'Sair' } : { voltar: 'Back', sair: 'Leave' }),
  }) as Record<'voltar' | 'sair', () => string>;

  beforeAll(() => bootstrapLocale());
  beforeEach(() => {
    prefs.set('aparencia.idioma', 'system');
    device.getLocales.mockReturnValue([{ languageCode: 'pt' }]);
    appState('active');
    device.getLocales.mockClear();
  });
  afterAll(() => {
    prefs.remove('aparencia.idioma');
    overwriteGetLocale(originalGetLocale);
  });

  test('muitas mensagens fazem uma consulta nativa só', () => {
    const m = messages();
    const texts = Array.from({ length: 50 }, () => [m.voltar(), m.sair()]).flat();
    expect(new Set(texts)).toEqual(new Set(['Voltar', 'Sair']));
    expect(device.getLocales).toHaveBeenCalledTimes(1);
  });

  test('voltar ao primeiro plano pega o idioma novo do sistema', () => {
    const m = messages();
    expect(m.voltar()).toBe('Voltar');
    appState('background');
    device.getLocales.mockReturnValue([{ languageCode: 'en' }]);
    appState('active');
    expect(m.voltar()).toBe('Back');
    expect(m.sair()).toBe('Leave');
    expect(device.getLocales).toHaveBeenCalledTimes(2);
  });

  test('escolha manual vale na hora, sem consultar o aparelho, e o sistema volta a valer', () => {
    const m = messages();
    prefs.set('aparencia.idioma', 'en');
    expect(m.voltar()).toBe('Back');
    expect(device.getLocales).not.toHaveBeenCalled();
    prefs.set('aparencia.idioma', 'system');
    expect(m.voltar()).toBe('Voltar');
    prefs.set('aparencia.idioma', 'en');
    expect(m.voltar()).toBe('Back');
  });
});
