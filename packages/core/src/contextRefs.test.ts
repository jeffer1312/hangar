import { describe, expect, it } from 'vitest';
import fixtures from './contextRefs.fixtures.json';
import {
  ELEMENT_NOTE, MODEL_NOTE, QUOTE_NOTE, SESSION_NOTE, buildQuoteRef, composeWithContextRefs, contextRefLabel, contextRefsPlainText,
  hasContextRefs, locateInMarkdown, locateQuote, parseContextRefs, quoteAffixesInMarkdown, quoteAffixes, quoteTooLong, citedRefs, refsForMessage, modelRefSpans, serializeContextRef,
  splitContextRefs, withContextRefComment, type ContextRef, type ModelRef, type QuoteRef, type SessionRef,
} from './contextRefs';
import { compactUserRow, parseContextRefs as parsePluginContextRefs } from '../../../plugins/hangar/hooks/contextRefs';

describe('contextRefs: casos compartilhados', () => {
  it('as notas são as do contrato', () => {
    expect(QUOTE_NOTE).toBe(fixtures.quoteNote);
    expect(ELEMENT_NOTE).toBe(fixtures.elementNote);
    expect(SESSION_NOTE).toBe(fixtures.sessionNote);
    expect(MODEL_NOTE).toBe(fixtures.modelNote);
  });

  for (const c of fixtures.serialize) {
    it(`monta: ${c.name}`, () => {
      expect(composeWithContextRefs(c.refs as ContextRef[], c.typed)).toBe(c.message);
    });
    it(`lê de volta: ${c.name}`, () => {
      expect(parseContextRefs(c.message)).toEqual(c.segments);
    });
  }

  for (const c of fixtures.parse) {
    it(`lê: ${c.name}`, () => {
      expect(parseContextRefs(c.message)).toEqual(c.segments);
    });
  }

  for (const c of fixtures.labels) {
    it(`rótulo: ${c.label}`, () => {
      expect(contextRefLabel(c.ref as ContextRef)).toBe(c.label);
    });
  }
});

describe('contextRefs: leitor do plugin', () => {
  // O kit de teste do plugin só roda dentro do Claude Code; o leitor dele é TypeScript puro.
  for (const c of [...fixtures.parse, ...fixtures.serialize]) {
    it(`o leitor do plugin lê: ${c.name}`, () => {
      expect(parsePluginContextRefs(c.message)).toEqual(c.segments);
    });
  }

  const message = (name: string) => fixtures.serialize.find((x) => x.name === name)!.message;

  it('linha compacta: elemento e citação com o comentário de cada um e o texto digitado por último', () => {
    expect(compactUserRow(message('elemento com comentário e citação juntos'))).toBe([
      'Elemento: button "Entrar agora" — http://127.0.0.1:5173/login?x=1&y=2',
      'deixe azul',
      '',
      '> guardado por **sessão**',
      '',
      'faça as duas coisas',
    ].join('\n'));
  });

  it('linha compacta: trecho longo fica em três linhas, com reticências', () => {
    expect(compactUserRow(message('citação que tenta fechar o bloco'))).toBe([
      '> linha 1',
      '> </hangar-text>',
      '> <hangar-ref kind="quote">…',
      'isso fecha o bloco?',
      '</HANGAR-REF>',
    ].join('\n'));
  });

  it('linha compacta: código mostra o arquivo e as linhas, o trecho e o comentário', () => {
    expect(compactUserRow(message('código com comentário e texto digitado'))).toBe([
      'Código: files.rs L12–L14',
      '> fn open(&self) {',
      '>     self.load("a\\tb");',
      '> }',
      'renomeie para read',
      '',
      'faça isso',
    ].join('\n'));
  });

  it('linha compacta: elemento sem papel nem nome mostra a tag', () => {
    expect(compactUserRow(message('elemento mínimo'))).toBe('Elemento: <div> — about:blank');
  });

  it('linha compacta: sem bloco lido fica como está', () => {
    for (const c of fixtures.parse.filter((x) => x.segments.every((s) => 'text' in s))) {
      expect(compactUserRow(c.message)).toBeNull();
    }
  });
});

const quote = (extra: Partial<QuoteRef> = {}): QuoteRef =>
  ({ kind: 'quote', source: 'ev-1', before: '', after: '', text: 'trecho', comment: '', ...extra });

describe('contextRefs: montagem', () => {
  it('sem citação, só o texto digitado sem bordas', () => {
    expect(composeWithContextRefs([], '  oi  ')).toBe('oi');
  });

  it('source fora do formato sai do bloco', () => {
    expect(serializeContextRef(quote({ source: 'com espaço' }))).not.toContain('source=');
    expect(serializeContextRef(quote({ source: 'x'.repeat(201) }))).not.toContain('source=');
  });

  it('comentário só de espaços não vira filho', () => {
    expect(serializeContextRef(quote({ comment: '   ' }))).not.toContain('<hangar-comment>');
  });

  it('buildQuoteRef corta prefixo e sufixo em 32 code points e recusa trecho vazio ou longo', () => {
    const r = buildQuoteRef({ source: 'ev', text: 'x', before: `${'a'.repeat(40)}😀`, after: `😀${'b'.repeat(40)}` });
    expect(Array.from(r!.before)).toHaveLength(32);
    expect(r!.before.endsWith('😀')).toBe(true);
    expect(Array.from(r!.after)).toHaveLength(32);
    expect(r!.after.startsWith('😀')).toBe(true);
    expect(buildQuoteRef({ source: 'ev', text: '  \n ' })).toBeNull();
    expect(buildQuoteRef({ source: 'ev', text: 'x'.repeat(8001) })).toBeNull();
    expect(buildQuoteRef({ source: 'ev', text: 'x'.repeat(8000) })).not.toBeNull();
    expect(buildQuoteRef({ source: 'id inválido', text: 'x' })!.source).toBe('');
  });

  it('quoteTooLong conta code points, não unidades UTF-16', () => {
    expect(quoteTooLong('😀'.repeat(8000))).toBe(false);
    expect(quoteTooLong('😀'.repeat(8001))).toBe(true);
  });

  it('quoteAffixes pega o contexto em volta do trecho', () => {
    expect(quoteAffixes('antes TRECHO depois', 6, 12)).toEqual({ before: 'antes ', after: ' depois' });
  });

  it('withContextRefComment troca só o comentário', () => {
    const r = withContextRefComment(quote(), 'novo');
    expect(r).toEqual(quote({ comment: 'novo' }));
  });
});

describe('contextRefs: modelo citado', () => {
  const model = (token: string, account = ''): ModelRef =>
    ({ kind: 'model', provider: 'claude', model: 'opus', label: token, account, accountLabel: account, token, comment: '' });

  it('acha o nome inteiro, e o mais longo vence', () => {
    const refs = [model('Opus 5'), model('Opus 5.6'), model('Opus 5 (casa)', 'casa')];
    const text = 'Opus 5.6 e Opus 5 (casa), depois Opus 5. MeuOpus 5 e Opus 5-mini não';
    expect(modelRefSpans(text, refs).map((s) => text.slice(s.start, s.end))).toEqual(['Opus 5.6', 'Opus 5 (casa)', 'Opus 5']);
  });

  it('vai com a mensagem só enquanto o nome está nela', () => {
    const refs: ContextRef[] = [model('Opus 5'), quote()];
    expect(refsForMessage(refs, 'peça ao Opus 5 isso')).toEqual(refs);
    expect(refsForMessage(refs, 'peça ao Opus isso')).toEqual([quote()]);
  });

  it('não se repete no texto de uma linha', () => {
    expect(contextRefsPlainText(composeWithContextRefs([model('Opus 5')], 'peça ao Opus 5 isso'))).toBe('peça ao Opus 5 isso');
  });
});

describe('contextRefs: volta', () => {
  const msg = composeWithContextRefs([quote({ text: 'guardado por sessão' })], 'explica');

  it('hasContextRefs e texto de uma linha', () => {
    expect(hasContextRefs(msg)).toBe(true);
    expect(hasContextRefs('sem bloco')).toBe(false);
    expect(contextRefsPlainText(msg)).toBe('“guardado por sessão” explica');
    expect(contextRefsPlainText('nada aqui')).toBe('nada aqui');
    expect(contextRefsPlainText(msg.slice(0, 60))).toBe('…');
  });

  it('splitContextRefs desmonta o formato do app e recusa bloco no meio do texto', () => {
    expect(splitContextRefs(msg)).toEqual({ refs: [quote({ text: 'guardado por sessão' })], typed: 'explica' });
    expect(splitContextRefs(`antes\n${msg}`)).toBeNull();
    expect(splitContextRefs('sem bloco')).toBeNull();
  });

  it('bloco torto antes de um válido não engole o válido', () => {
    const torto = '<hangar-ref kind="quote" v="1">\nsem fim\n';
    const segs = parseContextRefs(`${torto}${msg}`);
    expect(segs[0]).toEqual({ text: torto });
    expect('ref' in segs[1]).toBe(true);
  });

  it('nome de tag em maiúsculas não é bloco', () => {
    const upper = msg.replace('<hangar-ref', '<HANGAR-REF');
    expect(parseContextRefs(upper)).toEqual([{ text: upper }]);
  });
});

describe('locateQuote', () => {
  it('desempata pelo contexto', () => {
    const hay = 'o valor é 10. depois o valor é 10 de novo';
    expect(locateQuote(hay, 'valor é 10', 'depois o ', ' de novo')).toBe(hay.lastIndexOf('valor é 10'));
    expect(locateQuote(hay, 'valor é 10', 'o ', '. depois')).toBe(hay.indexOf('valor é 10'));
  });

  it('sem ocorrência devolve -1', () => {
    expect(locateQuote('abc', 'z')).toBe(-1);
    expect(locateQuote('abc', '')).toBe(-1);
  });
});

describe('trecho desenhado na fonte Markdown', () => {
  const src = 'O cache é guardado por **sessão** e expira em 1 h.';

  it('acha o trecho sem os marcadores e devolve prefixo e sufixo da fonte', () => {
    const at = locateInMarkdown(src, 'guardado por sessão')!;
    expect(src.slice(at.start, at.end)).toBe('guardado por **sessão');
    expect(quoteAffixesInMarkdown(src, 'guardado por sessão')).toEqual({ before: 'O cache é ', after: '** e expira em 1 h.' });
  });

  it('quebra de linha da seleção não atrapalha; trecho ausente fica sem contexto', () => {
    expect(locateInMarkdown('linha um\nlinha dois', 'um linha')).not.toBeNull();
    expect(quoteAffixesInMarkdown(src, 'não existe')).toEqual({ before: '', after: '' });
    expect(locateInMarkdown(src, '  ')).toBeNull();
  });

  it('refsForMessage filtra menções de sessão removidas pelo token completo no envio', () => {
    const api: SessionRef = { kind: 'session', target: 'api', name: 'api', machine: 'm1', machineLabel: 'M1', token: '@api', comment: '' };
    const api2: SessionRef = { kind: 'session', target: 'api2', name: 'api2', machine: 'm1', machineLabel: 'M1', token: '@api2', comment: '' };
    expect(refsForMessage([api, api2], 'checa @api2 agora')).toEqual([api2]);
    expect(refsForMessage([api, api2], '/status @api2')).toEqual([]);
    // A bandeja não perde a citação enquanto o comando ainda é digitado.
    expect(citedRefs([api, api2], '/status @api2')).toEqual([api2]);
  });
});
