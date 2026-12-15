import { describe, expect, test } from 'vitest';
import { questionParts } from './questionParts';

describe('questionParts', () => {
  test('preserva apóstrofo interno sem levar aspas ou pontuação de fora', () => {
    const url = "https://example.test/O'Reilly?q=1#part";
    expect(questionParts(`'${url}', “${url}”.`).filter(p => p.kind === 'link').map(p => p.text)).toEqual([url, url]);
  });
  test('preserva caminho, query, fragmento e parênteses balanceados sem pontuação externa', () => {
    expect(questionParts('(<https://example.test/a_(b)?x=1&y=2#part>).')).toEqual([
      { kind: 'text', text: '(<' },
      { kind: 'link', text: 'https://example.test/a_(b)?x=1&y=2#part' },
      { kind: 'text', text: '>).' },
    ]);
  });
  test('preserva rótulo e destino de um link Markdown sem duplicação', () => {
    expect(questionParts('[guia](https://example.test/a_(b)?x=1#part) e HTTPS://example.test/fim.')).toEqual([
      { kind: 'link', text: 'guia', href: 'https://example.test/a_(b)?x=1#part' },
      { kind: 'text', text: ' e ' },
      { kind: 'link', text: 'HTTPS://example.test/fim' },
      { kind: 'text', text: '.' },
    ]);
  });
  test('destino Markdown pode conter pares de parênteses aninhados e pontuação própria', () => {
    expect(questionParts('[guia](https://example.test/a_(b_(c))?q=hello!#part)')).toEqual([
      { kind: 'link', text: 'guia', href: 'https://example.test/a_(b_(c))?q=hello!#part' },
    ]);
  });
  test('texto sem URL fica igual', () => {
    expect(questionParts('Aprovar o plano?')).toEqual([{ kind: 'text', text: 'Aprovar o plano?' }]);
  });
  test('URL vira link e a pontuação final fica fora', () => {
    expect(questionParts('srv pede para abrir https://a.com/x?y=1: confirme.')).toEqual([
      { kind: 'text', text: 'srv pede para abrir ' },
      { kind: 'link', text: 'https://a.com/x?y=1' },
      { kind: 'text', text: ': confirme.' },
    ]);
    expect(questionParts('(veja http://a.com/b).')).toEqual([
      { kind: 'text', text: '(veja ' },
      { kind: 'link', text: 'http://a.com/b' },
      { kind: 'text', text: ').' },
    ]);
  });
  test('crases continuam code e não viram link', () => {
    expect(questionParts('rode `curl https://a.com` e abra https://b.com')).toEqual([
      { kind: 'text', text: 'rode ' },
      { kind: 'code', text: 'curl https://a.com' },
      { kind: 'text', text: ' e abra ' },
      { kind: 'link', text: 'https://b.com' },
    ]);
  });
  test('esquemas que não são http(s) não viram link', () => {
    const text = 'javascript:alert(1) ftp://a.com javascript:https://example.test';
    expect(questionParts(text)).toEqual([{ kind: 'text', text }]);
  });
});
