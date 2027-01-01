import { describe, expect, it } from 'vitest';
import {
  frameHeight, htmlPageFromResult, isHtmlRenderTool, localSiteTarget, pageExpandable, pageFetchState,
  pageFileName, pageUrls, parseHostMessage, reservedHeight, themedPageDocument,
} from './htmlPage';

const ref = { id: 'a1', title: 'T', height: null, heights: { '360': 500, '728': 380, '1000': 360 }, ownTheme: false };

describe('htmlPage', () => {
  it('troca só o bloco de tema e preserva a base', () => {
    const doc = '<html><head><style id="hangar-theme" data-base=":root{--radius:10px}">velho</style></head></html>';
    const out = themedPageDocument(doc, 'light', { '--foreground': '#111' });
    expect(out).toContain(':root{color-scheme:light;--foreground:#111}:root{--radius:10px}');
    expect(out).not.toContain('velho');
  });

  it('nomeia o arquivo salvo pelo título, sem o que os sistemas de arquivo recusam', () => {
    expect(pageFileName('Prova de redimensionamento')).toBe('Prova de redimensionamento.html');
    expect(pageFileName(' a/b: c*d?  "e" <f>|g\\h \t')).toBe('a b c d e f g h.html');
    expect(pageFileName('///')).toBe('pagina.html');
    expect(pageFileName('x'.repeat(300))).toHaveLength(120 + '.html'.length);
  });

  it('pede a fonte da página sem o que o servidor injeta', () => {
    expect(pageUrls('http://h', 's 1', 'a').source).toBe('http://h/api/sessions/s%201/pages/a?raw=1&source=1');
  });

  it('parte dos padrões do esquema guardados na página e aplica as cores do app por cima', () => {
    const doc = '<style id="hangar-theme" data-base=":root{--radius:10px}" data-dark="--info:#5b9cf5;--foreground:#ddd;" '
      + 'data-light="--info:#2f6fd6;--foreground:#222;">velho</style>';
    const out = themedPageDocument(doc, 'light', { '--foreground': '#111' });
    // A do cliente vem depois e vence; a que o cliente não manda fica com o padrão do esquema, não some.
    expect(out).toContain(':root{color-scheme:light;--info:#2f6fd6;--foreground:#222;--foreground:#111}:root{--radius:10px}');
    expect(out).toContain('data-dark="--info:#5b9cf5;--foreground:#ddd;"');
    expect(themedPageDocument(doc, 'dark', {})).toContain(':root{color-scheme:dark;--info:#5b9cf5;--foreground:#ddd;}');
    // Fonte padrão vem antes e a do cliente vence.
    const fonts = '<style id="hangar-theme" data-base="body{}" data-dark="--font-sans:Padrão;">x</style>';
    expect(themedPageDocument(fonts, 'dark', { '--font-sans': 'Geist' })).toContain(':root{color-scheme:dark;--font-sans:Padrão;--font-sans:Geist}body{}');
  });

  it('reconhece a tool do hangar e só ela', () => {
    expect(isHtmlRenderTool('mcp__hangar__html_render')).toBe(true);
    for (const n of ['hangar__html_render', 'hangar.html_render', 'hangar/html_render', 'mcp__hangar.html_render']) {
      expect(isHtmlRenderTool(n)).toBe(true);
    }
    expect(isHtmlRenderTool('mcp__outro__html_render')).toBe(false);
    expect(isHtmlRenderTool('mcp__xhangar__html_render')).toBe(false);
    expect(isHtmlRenderTool('hangar_html_render')).toBe(false);
    expect(isHtmlRenderTool('Read')).toBe(false);
  });

  it('lê a referência do resultado e ignora rascunho e erro', () => {
    const ok = JSON.stringify({ hangar_page: ref, message: 'x' });
    expect(htmlPageFromResult('mcp__hangar__html_render', ok)?.id).toBe('a1');
    expect(htmlPageFromResult('mcp__hangar__html_render', JSON.stringify({ draft: { id: 'b' } }))).toBeNull();
    expect(htmlPageFromResult('mcp__hangar__html_render', 'erro_pagina_invalida: title')).toBeNull();
    expect(htmlPageFromResult('Read', ok)).toBeNull();
  });

  it('tema próprio só com own_theme true; página antiga segue o tema do app', () => {
    const read = (page: object) => htmlPageFromResult('mcp__hangar__html_render', JSON.stringify({ hangar_page: page }));
    expect(read({ id: 'a', title: 'T' })?.ownTheme).toBe(false);
    expect(read({ id: 'a', title: 'T', own_theme: true })?.ownTheme).toBe(true);
    expect(read({ id: 'a', title: 'T', own_theme: 'sim' })?.ownTheme).toBe(false);
  });

  it('página de site leva a url; endereço que não é http(s) fica de fora', () => {
    const read = (page: object) => htmlPageFromResult('mcp__hangar__html_render', JSON.stringify({ hangar_page: page }));
    expect(read({ id: 'a', title: 'T', height: 640, url: 'http://localhost:3000/cidades' })?.url).toBe('http://localhost:3000/cidades');
    expect(read({ id: 'a', title: 'T' })?.url).toBeUndefined();
    expect(read({ id: 'a', title: 'T', url: 'javascript:alert(1)' })?.url).toBeUndefined();
  });

  it('lê a referência quando o resultado vem como lista de blocos de texto', () => {
    const text = JSON.stringify({ hangar_page: ref, message: 'x' });
    const blocks = JSON.stringify([{ type: 'text', text: text.slice(0, 10) }, { type: 'image' }, { type: 'text', text: text.slice(10) }]);
    expect(htmlPageFromResult('mcp__hangar__html_render', blocks)?.heights['728']).toBe(380);
    expect(htmlPageFromResult('mcp__hangar__html_render', JSON.stringify([{ type: 'text', text: 'erro' }]))).toBeNull();
  });

  it('alturas só de objeto simples e só números finitos positivos', () => {
    const heightsOf = (heights: unknown) =>
      htmlPageFromResult('mcp__hangar__html_render', JSON.stringify({ hangar_page: { id: 'a', title: 'T', heights } }))?.heights;
    expect(heightsOf({ '360': 500, '728': 0, '1000': -3, '1200': '400', '1400': null })).toEqual({ '360': 500 });
    expect(heightsOf([500, 380])).toEqual({});
    expect(heightsOf('500')).toEqual({});
  });

  it('lê o CallToolResult inteiro que o Codex grava, estruturado primeiro', () => {
    const text = JSON.stringify({ hangar_page: ref, message: 'x' });
    const structured = JSON.stringify({ content: [{ type: 'text', text: 'outro' }], structuredContent: { hangar_page: { ...ref, id: 's1' } } });
    expect(htmlPageFromResult('mcp__hangar__html_render', structured)?.id).toBe('s1');
    const onlyText = JSON.stringify({ content: [{ type: 'text', text: text.slice(0, 7) }, { type: 'text', text: text.slice(7) }] });
    expect(htmlPageFromResult('hangar.html_render', onlyText)?.id).toBe('a1');
    expect(htmlPageFromResult('mcp__hangar__html_render', JSON.stringify({ content: [{ type: 'text', text: 'erro' }], isError: true }))).toBeNull();
    // Estruturado sem a página não esconde a do texto; página já no topo não é desembrulhada.
    const emptyStructured = JSON.stringify({ content: [{ type: 'text', text }], structuredContent: {} });
    expect(htmlPageFromResult('mcp__hangar__html_render', emptyStructured)?.id).toBe('a1');
    const topLevel = JSON.stringify({ hangar_page: { ...ref, id: 'top' }, content: [{ type: 'text', text }] });
    expect(htmlPageFromResult('mcp__hangar__html_render', topLevel)?.id).toBe('top');
  });

  it('reserva a altura da largura medida mais próxima', () => {
    expect(reservedHeight(ref, 390)).toBe(500);
    expect(reservedHeight(ref, 700)).toBe(380);
    expect(reservedHeight({ ...ref, heights: {} }, 700)).toBe(240);
  });

  it('altura informada pela página vence, com teto do agente e limites', () => {
    expect(frameHeight(ref, 728, 420)).toBe(420);
    expect(frameHeight({ ...ref, height: 300 }, 728, 420)).toBe(300);
    expect(frameHeight(ref, 728, 5000)).toBe(4000);
    expect(frameHeight(ref, 728, 10)).toBe(80);
    expect(frameHeight(ref, 728, null)).toBe(380);
  });

  it('404 só é expirou com o código do servidor de páginas, rede é erro', () => {
    expect(pageFetchState(200)).toBe('ready');
    expect(pageFetchState(404, 'erro_pagina_expirou')).toBe('expired');
    expect(pageFetchState(404)).toBe('error');
    expect(pageFetchState(404, 'Not Found')).toBe('error');
    expect(pageFetchState(500)).toBe('error');
    expect(pageFetchState('network')).toBe('error');
  });
});

describe('localSiteTarget', () => {
  it('leva porta, caminho, busca e âncora do site local; https e endereço de fora ficam de fora', () => {
    expect(localSiteTarget('http://127.0.0.1:5173/app/x?a=1#/board')).toEqual({ port: 5173, path: '/app/x?a=1#/board' });
    expect(localSiteTarget('http://localhost:3000')).toEqual({ port: 3000, path: '/' });
    expect(localSiteTarget('http://localhost/')).toEqual({ port: 80, path: '/' });
    expect(localSiteTarget('https://localhost:8443/')).toBeNull();
    expect(localSiteTarget('http://192.168.0.5:3000/')).toBeNull();
  });

  it('só oferece o que o túnel alcança e não perde a busca com barra invertida', () => {
    expect(localSiteTarget('http://127.0.0.3:3000/')).toBeNull();
    expect(localSiteTarget('http://app.localhost:5173/app')).toBeNull();
    expect(localSiteTarget('http://u:p@localhost:3000/')).toBeNull();
    expect(localSiteTarget('http://localhost:3000/app?q=foo\\bar')).toEqual({ port: 3000, path: '/app?q=foo%5Cbar' });
  });
});

describe('tela cheia da página', () => {
  it('botão só com a página à vista e nunca para o site', () => {
    expect(pageExpandable(ref, 'ready')).toBe(true);
    for (const s of ['loading', 'error', 'expired'] as const) expect(pageExpandable(ref, s)).toBe(false);
    expect(pageExpandable({ ...ref, url: 'https://a.dev' }, 'ready')).toBe(false);
  });

  it('mensagem da página: só altura finita positiva e link http(s)', () => {
    const size = (h: unknown) => ({ jsonrpc: '2.0', method: 'ui/notifications/size-changed', params: { height: h } });
    expect(parseHostMessage(size(320))).toEqual({ kind: 'height', height: 320, viewport: false });
    expect(parseHostMessage(JSON.stringify(size(320)))).toEqual({ kind: 'height', height: 320, viewport: false });
    expect(parseHostMessage(size(-1))).toBeNull();
    expect(parseHostMessage(size('x'))).toBeNull();
    const link = (url: unknown) => ({ method: 'ui/open-link', params: { url } });
    expect(parseHostMessage(link('https://a.dev/x'))).toEqual({ kind: 'link', url: 'https://a.dev/x' });
    expect(parseHostMessage(link('javascript:alert(1)'))).toBeNull();
    expect(parseHostMessage('not json')).toBeNull();
    expect(parseHostMessage(null)).toBeNull();
  });

  it('copiar que a página não conseguiu: só texto', () => {
    const copy = (text: unknown) => ({ jsonrpc: '2.0', method: 'ui/copy', params: { text } });
    expect(parseHostMessage(copy('abc'))).toEqual({ kind: 'copy', text: 'abc' });
    expect(parseHostMessage(JSON.stringify(copy('')))).toEqual({ kind: 'copy', text: '' });
    expect(parseHostMessage(copy(42))).toBeNull();
    expect(parseHostMessage({ method: 'ui/copy' })).toBeNull();
  });

  it('antes e depois: cortinas com medidas finitas e modo conhecido', () => {
    const stages = (value: unknown) => parseHostMessage({ method: 'ui/compare-stages', params: { stages: value } });
    expect(stages([[0, 10, 300, 200, 50]])).toEqual({ kind: 'stages', stages: [[0, 10, 300, 200, 50]] });
    expect(stages([])).toEqual({ kind: 'stages', stages: [] });
    for (const bad of [[[0, 10, 300, 200]], [[0, 10, 300, null, 50]], ['x'], Array(13).fill([0, 0, 1, 1, 0]), null]) expect(stages(bad)).toBeNull();
    expect(parseHostMessage({ method: 'ui/compare-mode', params: { mode: 'side' } })).toEqual({ kind: 'compare', mode: 'side' });
    expect(parseHostMessage({ method: 'ui/compare-mode', params: { mode: 'x");alert(1)//' } })).toBeNull();
  });

  it('pedido da apresentação: só com número, chave e operação conhecida', () => {
    const ask = (params: unknown) => parseHostMessage({ jsonrpc: '2.0', method: 'ui/presentation', params });
    expect(ask({ key: 'k', id: 1, op: 'state', state: { a: 1 } })).toMatchObject({ kind: 'presentation', ask: { id: 1, key: 'k', op: 'state' } });
    expect(ask({ key: 'k', id: 2, op: 'message', text: 'Escolhi o segundo nome' })).toMatchObject({ ask: { op: 'message', text: 'Escolhi o segundo nome' } });
    for (const bad of [{ key: 'k', op: 'keep' }, { id: 1, op: 'keep' }, { key: 'k', id: 1, op: 'apagar_tudo' }, { key: 'k', id: 1, op: 'message' }, null]) expect(ask(bad)).toBeNull();
  });
});
