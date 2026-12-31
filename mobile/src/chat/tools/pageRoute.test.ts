import { describe, expect, it } from 'vitest';
import { pageFromParams, pageScreenHref, portFromParam, portTunnelHref, tunnelPathFromParam } from './pageRoute';

const page = { id: 'p1', title: 'Gráfico & vendas', height: null, heights: {}, ownTheme: false };

describe('rota da página em tela cheia', () => {
  it('leva id e título, e o tema próprio só quando há', () => {
    expect(pageScreenHref('srv', 'sessao-1', page)).toBe('/s/srv/sessao-1/page?id=p1&title=Gr%C3%A1fico+%26+vendas');
    expect(pageScreenHref('srv', 'sessao-1', { ...page, ownTheme: true })).toContain('&own=1');
  });

  it('codifica servidor e sessão como segmentos, mantendo a consulta', () => {
    const href = pageScreenHref('lab/1', 'sessao?a#b', page);
    expect(href).toBe('/s/lab%2F1/sessao%3Fa%23b/page?id=p1&title=Gr%C3%A1fico+%26+vendas');
    const [, s, server, name, rest] = href.split('/');
    expect([s, decodeURIComponent(server), decodeURIComponent(name), rest.split('?')[0]]).toEqual(['s', 'lab/1', 'sessao?a#b', 'page']);
  });

  it('lê os parâmetros de volta; sem id não há página', () => {
    expect(pageFromParams({ id: 'p1', title: 'Gráfico & vendas' })).toEqual(page);
    expect(pageFromParams({ id: ['p1'], title: [''], own: '1' })).toEqual({ ...page, title: 'p1', ownTheme: true });
    expect(pageFromParams({ title: 'x' })).toBeNull();
  });

  it('a chave da apresentação vai e volta', () => {
    const href = pageScreenHref('srv', 'sessao-1', { ...page, presentation: { key: 'abc', scenes: 3 } });
    const params = Object.fromEntries(new URLSearchParams(href.split('?')[1]));
    expect(pageFromParams(params)?.presentation?.key).toBe('abc');
  });

  it('porta da rota só de 1 a 65535, inteira', () => {
    expect(portFromParam('3000')).toBe(3000);
    expect(portFromParam(['65535'])).toBe(65535);
    for (const bad of ['', '0', '65536', '-1', '80.5', 'abc', undefined]) expect(portFromParam(bad)).toBeNull();
  });

  it('o túnel leva o caminho do site, que volta igual; fora de um caminho da porta, abre a raiz', () => {
    const href = portTunnelHref('srv', 'sessao-1', 5173, '/app?a=1#/board');
    expect(href).toBe('/s/srv/sessao-1/port?port=5173&path=%2Fapp%3Fa%3D1%23%2Fboard');
    expect(tunnelPathFromParam(new URLSearchParams(href.split('?')[1]).get('path') ?? undefined)).toBe('/app?a=1#/board');
    expect(portTunnelHref('srv', 'sessao-1', 3000)).toBe('/s/srv/sessao-1/port?port=3000');
    for (const bad of ['', 'evil.com', 'http://x/', '/a b', '/a\\b', undefined]) expect(tunnelPathFromParam(bad)).toBe('/');
  });
});
