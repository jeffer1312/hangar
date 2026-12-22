import { describe, expect, it } from 'vitest';
import type { DreamProject } from './dream';
import { boldParts, dreamAllSummary, dreamFolderCountText, dreamFolderLabels, dreamFolderNames, dreamFolderScanText, dreamProjectsByNotes, newDreamProjectsText, sharedDreamNames,
  splitDreamProjects, suggestDreamFolders, visibleDreamProjects, withDreamChanges } from './dreamProjects';
import * as m from './paraglide/messages';

const project = (id: string, enabled: boolean, extra: Partial<DreamProject> = {}): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null,
  last_error: null, needs_confirm: false, ...extra,
});

describe('projetos que sonham', () => {
  it('filtra por ligado e busca no nome e na pasta', () => {
    const list = [project('hangar', true), project('promedico', false, { path: '/home/x/sistemas/promedico' }), project('tmp', false)];
    expect(visibleDreamProjects(list, 'on', '').map((p) => p.id)).toEqual(['hangar']);
    expect(visibleDreamProjects(list, 'off', 'SISTEMAS').map((p) => p.id)).toEqual(['promedico']);
    expect(visibleDreamProjects(list, 'all', 'nada')).toEqual([]);
  });

  it('ordena pelo nome sem olhar maiúscula e desempata pela pasta', () => {
    const list = [project('z', false, { name: 'zeta' }), project('p2', false, { name: 'promedico', path: '/home/x/sistemas/promedico' }),
      project('A', false, { name: 'Alfa' }), project('p1', false, { name: 'promedico', path: '/home/x/legado/promedico' })];
    expect(visibleDreamProjects(list, 'all', '').map((p) => p.id)).toEqual(['A', 'p1', 'p2', 'z']);
  });

  it('o "Todos" fica em três estados e só acende o modo comum a todos', () => {
    expect(dreamAllSummary([project('a', false), project('b', false)])).toMatchObject({ on: 0, checked: false, mode: 'key' });
    expect(dreamAllSummary([project('a', true), project('b', false, { mode: 'account' })])).toMatchObject({ on: 1, total: 2, checked: 'mixed', mode: null });
    expect(dreamAllSummary([project('a', true), project('b', true)]).checked).toBe(true);
    expect(dreamAllSummary([]).checked).toBe(false);
  });

  it('fora das pastas só entra na lista principal quem está ligado, e o "Todos" conta só ela', () => {
    const list = [project('dentro', false, { folder: '/home/x/Projetos', outside: false }), project('fora', false, { outside: true }),
      project('fora ligado', true, { outside: true }), project('Pessoal', true, { folder: null })];
    const { main, outside } = splitDreamProjects(list);
    expect(main.map((p) => p.id)).toEqual(['dentro', 'fora ligado', 'Pessoal']);
    expect(outside.map((p) => p.id)).toEqual(['fora']);
    expect(dreamAllSummary(main)).toMatchObject({ on: 2, total: 3 });
    expect(splitDreamProjects(withDreamChanges(list, { fora: { enabled: true } })).outside).toEqual([]);
  });

  it('servidor sem pastas, ou nenhuma escolhida: tudo fica na lista principal', () => {
    const list = [project('a', false), project('b', true, { folder: null, outside: false })];
    expect(splitDreamProjects(list)).toEqual({ main: list, outside: [] });
  });

  it('nomes das pastas, a contagem de cada uma e o texto dos projetos novos', () => {
    const [a, b] = ['/home/x/Projetos', '/home/x/Área de trabalho/promedico'];
    expect(dreamFolderNames([])).toBe('');
    expect(dreamFolderNames([a])).toBe('Projetos');
    expect(dreamFolderNames([a, b])).toBe(m.assistant_page_and({ a: 'Projetos', b: 'promedico' }));
    const list = [project('p1', false, { folder: a }), project('p2', true, { folder: b }), project('p3', false, { folder: b }), project('p4', false, { outside: true })];
    expect(dreamFolderCountText(a, list)).toBe(m.dream_folders_count_one({ folder: '~/Projetos' }));
    expect(dreamFolderCountText(b, list)).toBe(m.dream_folders_count({ folder: '~/Área de trabalho/promedico', n: 2 }));
    expect(dreamFolderCountText('/srv/vazia', list)).toBe(m.dream_folders_count({ folder: '/srv/vazia', n: 0 }));
    expect(newDreamProjectsText(false)).toBe(m.mobile_memory_dream_new_sub_off());
    expect(newDreamProjectsText(true, true)).toBe(m.dream_folders_new_only({ state: m.mobile_memory_dream_new_sub_on() }));
  });

  it('pastas de mesmo nome aparecem pelo caminho, só elas', () => {
    const folders = ['/home/x/a/web', '/home/x/Projetos', '/srv/web'];
    expect(dreamFolderLabels(folders)).toEqual(['~/a/web', 'Projetos', '/srv/web']);
    expect(dreamFolderNames(folders)).toBe(m.assistant_page_and({ a: '~/a/web, Projetos', b: '/srv/web' }));
  });

  it('só avisa da procura nas pastas novas quando ela ainda anda ou não leu tudo', () => {
    expect(dreamFolderScanText('running')).toBe(m.dream_folders_scan_running());
    expect(dreamFolderScanText('partial')).toBe(m.dream_folders_scan_partial());
    expect(dreamFolderScanText('done')).toBeNull();
    expect(dreamFolderScanText(undefined)).toBeNull();
  });

  const at = (...paths: (string | null)[]) => paths.map((path, i) => project(`p${i}`, false, { path }));

  it('sugere as pastas com dois projetos ou mais, da mais cheia para a menos, até quatro', () => {
    const list = at('/w/b/1', '/w/b/2', '/w/a/1', '/w/a/2', '/w/c/1', '/w/c/2', '/w/c/fundo/3', '/w/d/1', '/w/d/2', '/w/e/1', '/w/e/2', '/w/so/1', null);
    expect(suggestDreamFolders(list, [])).toEqual([
      { folder: '/w/c', count: 3 }, { folder: '/w/a', count: 2 }, { folder: '/w/b', count: 2 }, { folder: '/w/d', count: 2 },
    ]);
  });

  it('não sugere a escolhida, a de dentro dela, a pasta pessoal, a de cima dela nem a raiz', () => {
    const list = at('/home/x', '/home/y', '/home/x/um', '/home/x/dois', '/root/um', '/root/dois', '/srv1', '/srv2', '/home/x/Projetos/a', '/home/x/Projetos/b',
      '/home/x/Projetos/sub/c', '/home/x/Projetos/sub/d', '/home/x/Projetos2/a', '/home/x/Projetos2/b');
    expect(suggestDreamFolders(list, ['/home/x/Projetos'])).toEqual([{ folder: '/home/x/Projetos2', count: 2 }]);
    // Escolhida só a de dentro, a de fora conta o que sobra.
    expect(suggestDreamFolders(list, ['/home/x/Projetos/sub', '/home/x/Projetos2'])).toEqual([{ folder: '/home/x/Projetos', count: 2 }]);
  });

  it('caminhos do Windows seguem as mesmas regras, sem olhar maiúscula na escolhida', () => {
    const list = at('c:\\sistemas\\a', 'C:\\Sistemas\\b', 'C:\\um', 'C:\\dois', 'C:\\Users\\ana', 'C:\\Users\\bia', 'C:\\Users\\ana\\x', 'C:\\Users\\ana\\y',
      '\\\\srv\\share\\a', '\\\\srv\\share\\b');
    expect(suggestDreamFolders(list, [])).toEqual([{ folder: 'C:\\Sistemas', count: 2 }]);
    expect(suggestDreamFolders(list, ['c:\\sistemas'])).toEqual([]);
  });

  it('ordena pelas notas e depois pelo nome; sem contagem, só pelo nome', () => {
    const list = [project('c', false), project('b', false), project('a', false), project('d', false)];
    const ids = (notes: [string, number][]) => dreamProjectsByNotes(list, new Map(notes)).map((p) => p.id);
    expect(ids([])).toEqual(['a', 'b', 'c', 'd']);
    expect(ids([['a', 0], ['b', 6], ['c', 6], ['d', 272]])).toEqual(['d', 'b', 'c', 'a']);
    expect(ids([['c', 0]])).toEqual(['c', 'a', 'b', 'd']);
  });

  it('mudança otimista troca só o projeto mudado e mantém os outros objetos', () => {
    const list = [project('a', false), project('b', false)];
    const next = withDreamChanges(list, { b: { enabled: true } });
    expect(next[0]).toBe(list[0]);
    expect(next[1].enabled).toBe(true);
  });

  it('só nome repetido pede a pasta; negrito do texto traduzido', () => {
    expect([...sharedDreamNames([project('a', false), project('b', false, { name: 'a' }), project('c', false)])]).toEqual(['a']);
    expect(boldParts('**Chave** usa a chave. **Conta** usa a cota.')).toEqual([
      { text: 'Chave', bold: true }, { text: ' usa a chave. ', bold: false }, { text: 'Conta', bold: true }, { text: ' usa a cota.', bold: false },
    ]);
  });
});
