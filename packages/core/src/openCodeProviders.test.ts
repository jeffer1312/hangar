import { describe, expect, it } from 'vitest';
import { groupOpenCodeProviders, openCodeAnswer, openCodeFields, type OpenCodeField, type OpenCodeProvider } from './openCodeProviders';

const provider = (id: string, popular = false, connected = false): OpenCodeProvider => ({
  id, name: id.toUpperCase(), popular, methods: [],
  connections: connected ? [{ id: 'crd', type: 'key', label: 'k', problem: null }] : [],
});
const field = (key: string, extra: Partial<OpenCodeField> = {}): OpenCodeField => ({ key, type: 'string', ...extra });

describe('provedores do OpenCode', () => {
  it('separa conectados, populares e o resto, e a busca vale nos três', () => {
    const list = [provider('openai', true, true), provider('google', true), provider('abacus'), provider('groq')];
    const ids = (term: string) => Object.values(groupOpenCodeProviders(list, term)).map((part) => part.map((one) => one.id));
    expect(ids('')).toEqual([['openai'], ['google'], ['abacus', 'groq']]);
    expect(ids(' GO ')).toEqual([[], ['google'], []]);
  });

  it('campo condicionado só aparece com a resposta que o pede', () => {
    const fields = [field('tipo', { default: 'nuvem' }), field('url', { required: true, when: [{ key: 'tipo', op: 'eq', value: 'local' }] })];
    expect(openCodeFields(fields, {}).map((one) => one.key)).toEqual(['tipo']);
    expect(openCodeAnswer(fields, {})).toEqual({ answer: { tipo: 'nuvem' } });
    expect(openCodeAnswer(fields, { tipo: 'local' })).toEqual({ missing: fields[1] });
    expect(openCodeAnswer(fields, { tipo: 'local', url: ' http://x ' })).toEqual({ answer: { tipo: 'local', url: 'http://x' } });
  });

  it('condição sobre campo sem resposta ou escondido não vale, nem com "diferente de"', () => {
    const fields = [field('modo'), field('regiao', { required: true, when: [{ key: 'modo', op: 'neq', value: 'local' }] }),
      field('zona', { when: [{ key: 'regiao', op: 'eq', value: 'br' }] })];
    const shown = (typed: Record<string, string>) => openCodeFields(fields, typed).map((one) => one.key);
    expect(shown({})).toEqual(['modo']);
    expect(shown({ modo: 'nuvem', regiao: 'br' })).toEqual(['modo', 'regiao', 'zona']);
    expect(shown({ modo: 'local', regiao: 'br' })).toEqual(['modo']);
  });

  it('o link precisa ser aberto, e o campo escondido manda o padrão dele', () => {
    const fields = [field('termos', { type: 'external', url: 'https://x' }), field('origem', { hidden: true, default: 'hangar' })];
    expect(openCodeAnswer(fields, {})).toEqual({ missing: fields[0] });
    expect(openCodeAnswer(fields, { termos: true })).toEqual({ answer: { termos: true, origem: 'hangar' } });
  });

  it('número digitado vai como número, e o que não é número não vai', () => {
    const fields = [field('porta', { type: 'integer' })];
    expect(openCodeAnswer(fields, { porta: '8080' })).toEqual({ answer: { porta: 8080 } });
    for (const bad of ['abc', '80.5']) expect(openCodeAnswer(fields, { porta: bad })).toEqual({ missing: fields[0] });
    expect(openCodeAnswer(fields, {})).toEqual({ answer: {} });
  });

  it('condição sobre número compara o número, não o texto digitado', () => {
    const fields = [field('nivel', { type: 'number' }), field('extra', { when: [{ key: 'nivel', op: 'eq', value: 3 }] })];
    expect(openCodeFields(fields, { nivel: '3' }).map((one) => one.key)).toEqual(['nivel', 'extra']);
    expect(openCodeFields(fields, { nivel: '4' }).map((one) => one.key)).toEqual(['nivel']);
  });

  it('campo com nome que todo objeto já tem vale como os outros', () => {
    const fields = [field('constructor', { hidden: true, default: 'client' }), field('__proto__')];
    const typed = Object.fromEntries([['__proto__', 'x']]);
    const result = openCodeAnswer(fields, typed);
    expect('answer' in result && Object.entries(result.answer)).toEqual([['constructor', 'client'], ['__proto__', 'x']]);
  });

  it('sim ou não obrigatório sem padrão vale "não" sem ninguém tocar nele', () => {
    expect(openCodeAnswer([field('ativo', { type: 'boolean', required: true })], {})).toEqual({ answer: { ativo: false } });
  });
});
