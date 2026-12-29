import { describe, expect, it } from 'vitest';
import {
  groupVisualPairsByTurn, parseVisualListing, parseVisualPair, reuseVisualPairs, visualBytes, visualBytesDelta,
  visualComparePath, visualImageSource, visualPath, visualPercent, visualSizeLabel, type VisualPair,
} from './visual';

const pairRaw = (id: string, created_at: number, extra: Record<string, unknown> = {}) => ({
  id, url: 'http://localhost:5173/pedidos', source: 'auto', created_at, width: 1280, height: 800,
  before_bytes: 182_000, after_bytes: 190_000, changed: 0.142, regions: [{ x: 1, y: 2, w: 3, h: 4 }], masks: [], ...extra,
});
const pair = (id: string, created_at: number, extra: Record<string, unknown> = {}) => parseVisualPair(pairRaw(id, created_at, extra))!;

describe('porcentagem da tela que mudou', () => {
  it('zero, abaixo de 1% com uma casa e inteiro acima', () => {
    expect(visualPercent(0, 'pt')).toBe('0%');
    expect(visualPercent(0.004, 'pt')).toBe('0,4%');
    expect(visualPercent(0.004, 'en')).toBe('0.4%');
    expect(visualPercent(0.142, 'pt')).toBe('14%');
    expect(visualPercent(0.146, 'en')).toBe('15%');
  });

  it('mudança mínima não vira zero, e quase 1% sobe para 1%', () => {
    expect(visualPercent(0.0001, 'pt')).toBe('0,1%');
    expect(visualPercent(0.00996, 'pt')).toBe('1%');
  });

  it('valor fora da faixa ou inválido fica nos limites', () => {
    expect(visualPercent(Number.NaN, 'pt')).toBe('0%');
    expect(visualPercent(-1, 'pt')).toBe('0%');
    expect(visualPercent(3, 'pt')).toBe('100%');
  });
});

describe('tamanho e variação', () => {
  it('bytes em B, kB e MB com o separador do idioma', () => {
    expect(visualBytes(512, 'pt')).toBe('512 B');
    expect(visualBytes(182_400, 'pt')).toBe('182 kB');
    expect(visualBytes(999_600, 'pt')).toBe('1,0 MB');
    expect(visualBytes(1_400_000, 'en')).toBe('1.4 MB');
  });

  it('variação do depois sobre o antes', () => {
    expect(visualBytesDelta(182_000, 190_000)).toBe('+4%');
    expect(visualBytesDelta(200_000, 194_000)).toBe('\u22123%');
    expect(visualBytesDelta(100, 100)).toBe('0%');
    expect(visualBytesDelta(0, 100)).toBeNull();
  });

  it('o lado de depois leva a variação', () => {
    const p = pair('a', 1);
    expect(visualSizeLabel(p, 'before', 'pt')).toBe('1280\u00d7800 · 182 kB');
    expect(visualSizeLabel(p, 'after', 'pt')).toBe('1280\u00d7800 · 190 kB · +4%');
  });
});

describe('endereço', () => {
  it('caminho para o celular', () => {
    expect(visualPath('http://localhost:5173/pedidos/novo?x=1')).toBe('/pedidos/novo?x=1');
    expect(visualPath('http://localhost:5173')).toBe('/');
    expect(visualPath('pedidos')).toBe('pedidos');
  });
});

describe('leitura da resposta', () => {
  it('lê a lista e deixa de fora o par torto', () => {
    const listing = parseVisualListing({ enabled: true, session: null, pairs: [pairRaw('a', 1), { id: 'b' }, pairRaw('c', 2, { width: 0 })] });
    expect(listing?.session).toBeNull();
    expect(listing?.pairs.map((p) => p.id)).toEqual(['a']);
  });

  it('forma errada no topo é null', () => {
    expect(parseVisualListing({ enabled: 'sim', pairs: [] })).toBeNull();
    expect(parseVisualListing({ enabled: true, session: 'x', pairs: [] })).toBeNull();
    expect(parseVisualListing(null)).toBeNull();
  });

  it('máscara torta derruba o par', () => {
    expect(parseVisualPair(pairRaw('a', 1, { masks: [{ x: 1, y: 2 }] }))).toBeNull();
    expect(parseVisualPair(pairRaw('a', 1, { source: 'outra' }))).toBeNull();
  });

  it('par marcado pelo dono no navegador entra na lista', () => {
    expect(parseVisualPair(pairRaw('a', 1, { source: 'owner' }))?.source).toBe('owner');
  });

  it('a comparação em HTML só vale com as duas cópias', () => {
    expect(parseVisualPair(pairRaw('a', 1, { html: true }))?.html).toBe(true);
    expect(parseVisualPair(pairRaw('a', 1))?.html).toBe(false);
  });

  it('o caminho da comparação leva o nome escapado e o idioma', () => {
    expect(visualComparePath('web app', '17-2', 'en')).toBe('/api/sessions/web%20app/visual/17-2/compare?lang=en');
  });
});

describe('imagem do par', () => {
  const server = { id: 's', label: 'pc', baseUrl: 'http://pc:8765', token: 'tok' };

  it('token no cabeçalho, nunca na URL', () => {
    const src = visualImageSource(server, 'minha sessão', pair('1-0', 1), 'before');
    expect(src.uri).toBe('http://pc:8765/api/sessions/minha%20sess%C3%A3o/visual/1-0/before.png');
    expect(src.headers).toEqual({ Authorization: 'Bearer tok' });
  });

  it('a diferença muda de URL quando as máscaras mudam', () => {
    const a = visualImageSource(server, 'x', pair('1', 1), 'diff').uri;
    const b = visualImageSource(server, 'x', pair('1', 1, { masks: [{ x: 1, y: 1, w: 5, h: 5 }] }), 'diff').uri;
    expect(a).not.toBe(b);
    expect(a.startsWith('http://pc:8765/api/sessions/x/visual/1/diff.png?m=')).toBe(true);
  });

  it('a largura pede a miniatura de antes e depois, nunca da diferença', () => {
    const p = pair('1', 1);
    expect(visualImageSource(server, 'x', p, 'before', 174).uri).toBe('http://pc:8765/api/sessions/x/visual/1/before.png?w=174');
    expect(visualImageSource(server, 'x', p, 'after', 174).uri).toBe('http://pc:8765/api/sessions/x/visual/1/after.png?w=174');
    expect(visualImageSource(server, 'x', p, 'diff', 174).uri).toBe(visualImageSource(server, 'x', p, 'diff').uri);
  });
});

describe('pares por turno', () => {
  it('cada par cai no turno aberto antes do print, em ordem de tempo', () => {
    const pairs: VisualPair[] = [pair('c', 350), pair('a', 120), pair('b', 110), pair('x', 50)];
    const groups = groupVisualPairsByTurn(pairs, [100, 200, 300]);
    expect(groups.map((g) => [g.turn, g.pairs.map((p) => p.id)])).toEqual([[-1, ['x']], [0, ['b', 'a']], [2, ['c']]]);
  });

  it('sem turno conhecido tudo fica em -1', () => {
    expect(groupVisualPairsByTurn([pair('a', 1)], []).map((g) => g.turn)).toEqual([-1]);
  });

  it('par igual mantém o mesmo objeto entre leituras', () => {
    const before = [pair('a', 1), pair('b', 2)];
    const next = reuseVisualPairs(before, [pair('a', 1), pair('b', 2, { changed: 0.5 })]);
    expect(next[0]).toBe(before[0]);
    expect(next[1]).not.toBe(before[1]);
  });
});
