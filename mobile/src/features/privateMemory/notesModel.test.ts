import { describe, expect, it } from 'vitest';
import type { MemoryClaudeGroup, MemoryClaudeImport } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import {
  draftSource, kindTag, moreText, placeParam, relativeFile, taughtTitle, usesShort, validFor,
} from './notesModel';
import {
  claudeEntered, claudeLeftOut, claudeNewNotes, claudeSummary, importTargets, keepLeftOut, leftOutText, undoLeft, undoTargets, undoText,
  type LeftOut,
} from './transferModel';

describe('lista de notas', () => {
  it('lugar da rota: camadas e projeto; o resto não abre', () => {
    expect(placeParam('pessoal')).toBe('pessoal');
    expect(placeParam('projeto:abc')).toBe('projeto:abc');
    expect(placeParam('projeto:')).toBeNull();
    expect(placeParam('equipe')).toBeNull();
    expect(placeParam(undefined)).toBeNull();
  });

  it('uso curto e o "Mostrar mais" com o teto da busca', () => {
    expect(usesShort(14)).toBe(m.mobile_memory_reads_short({ n: 14 }));
    expect(usesShort(0)).toBe(m.mobile_memory_never_used());
    expect(moreText(5, 318)).toBe(m.mobile_memory_more({ shown: 5, total: 318 }));
    expect(moreText(30, 100, true)).toBe(m.mobile_memory_more({ shown: 30, total: m.memory_page_at_least({ n: 100 }) }));
  });

  it('tipo da nota com o tom da etiqueta', () => {
    expect(kindTag('decision')).toEqual({ text: m.memory_beta_decision(), tone: 'accent' });
    expect(kindTag('solution').tone).toBe('ok');
    expect(kindTag('summary').tone).toBe('warn');
  });

  it('título da nota ensinada é a primeira linha, cortada', () => {
    expect(taughtTitle('  Build pesado é um por vez\nporque derruba o tmux')).toBe('Build pesado é um por vez');
    const long = 'a'.repeat(100);
    expect(taughtTitle(long)).toHaveLength(80);
    expect(taughtTitle(long).endsWith('…')).toBe(true);
  });
});

describe('nota aberta', () => {
  it('arquivo relativo à pasta do lugar; fora dela, com ~', () => {
    expect(relativeFile('/home/j/.hangar/memory/private/hangar/decisions/x.md', '/home/j/.hangar/memory/private/hangar/'))
      .toBe('decisions/x.md');
    expect(relativeFile('/home/j/outro/x.md', '/srv/memory')).toBe('~/outro/x.md');
  });

  it('para quem vale, por lugar', () => {
    expect(validFor('projeto:a', 'hangar')).toBe(m.mobile_memory_valid_project({ name: 'hangar' }));
    expect(validFor('pessoal', 'x')).toBe(m.mobile_memory_valid_personal());
  });
});

describe('equipe', () => {
  it('quem preparou o rascunho', () => {
    expect(draftSource(null)).toBe(m.mobile_memory_draft_by_you());
    expect(draftSource('claude')).toBe(m.mobile_memory_draft_by_agent({ agent: 'Claude' }));
  });
});

describe('trazer e levar', () => {
  const group = (id: string, accounts: string[], total: number, existing: number): MemoryClaudeGroup => ({
    project_id: id, project_label: id, total_notes: total, existing_notes: existing,
    sources: accounts.map((account) => ({ source_id: `${account}/${id}`, account, folder: id, label: id, project_label: id, note_count: total, matches_current: false })),
  });

  it('resumo conta projetos e contas distintas; nota nova é o que ainda não está aqui', () => {
    const groups = [group('hangar', ['.claude', '.claude-trabalho'], 48, 12), group('web', ['.claude-trabalho'], 6, 6)];
    expect(claudeSummary(groups)).toBe(m.mobile_memory_claude_found({ projects: m.mobile_memory_projects_many({ n: 2 }), n: 2 }));
    expect(claudeSummary([groups[1]])).toBe(m.mobile_memory_claude_found_one({ projects: m.mobile_memory_projects_one() }));
    expect(claudeNewNotes(groups[0])).toBe(36);
    expect(claudeNewNotes({ total_notes: 3, existing_notes: 5 })).toBe(0);
  });

  it('desfazer só o que entrou num projeto resolvido; falhas numa frase', () => {
    const result: MemoryClaudeImport = {
      imported_notes: 4,
      projects: [
        { project_id: 'a', project_label: 'hangar', imported: 4, skipped: 0, batch: 'b1' },
        { project_id: '', project_label: 'perdido', imported: 0, skipped: 0, batch: '', error: 'sem pasta' },
        { project_id: 'c', project_label: 'web', imported: 0, skipped: 2, batch: 'b3',
          skipped_notes: [{ source: '.claude/web', file: 'b.md', reason: 'too_large' }] },
        { project_id: 'd', project_label: 'Pessoal', layer: 'pessoal', imported: 1, skipped: 0, batch: 'b4' },
      ],
      missing_sources: ['x'],
    };
    expect(undoTargets(result)).toEqual([{ place: 'projeto:a', batch: 'b1' }, { place: 'pessoal', batch: 'b4' }]);
    expect(leftOutText(claudeLeftOut(result, []))).toBe([m.mobile_memory_claude_failed({ projects: 'perdido' }),
      m.memory_claude_skipped({ files: `.claude/web/b.md (${m.memory_claude_skipped_too_large()})` }), m.mobile_memory_claude_missing({ n: 1 })].join(' '));
    expect(leftOutText(claudeLeftOut({ imported_notes: 1, projects: [] }, []))).toBe('');
  });

  it('o que ficou de fora espera por importação e só sai quando a mesma nota entra', () => {
    const [web, app] = [group('web', ['.claude'], 2, 0), group('app', ['.claude'], 1, 0)];
    const project = (id: string, files: string[]) => ({ project_id: id, project_label: id, imported: 1, skipped: 0, batch: `b-${id}`,
      skipped_notes: files.map((file) => ({ source: `.claude/${id}`, file, reason: 'io' })) });
    const run = (was: LeftOut[][], groups: MemoryClaudeGroup[], result: MemoryClaudeImport) => {
      const left = claudeLeftOut(result, groups);
      return keepLeftOut(was, left, claudeEntered(groups, left));
    };
    const texts = (all: LeftOut[][]) => all.map(leftOutText);
    const said = (...files: string[]) => m.memory_claude_skipped({ files: files.map((file) => `.claude/${file} (${m.memory_claude_skipped_io()})`).join(', ') });

    const first = run([], [web], { imported_notes: 1, projects: [project('web', ['a.md', 'b.md'])] });
    const second = run(first, [app], { imported_notes: 1, projects: [project('app', ['c.md'])] });
    expect(texts(second)).toEqual([said('web/a.md', 'web/b.md'), said('app/c.md')]);
    // O projeto que falhou inteiro não prova que a nota entrou.
    const failed = run(second, [web], { imported_notes: 0, projects: [{ ...project('web', []), error: 'disco' }] });
    expect(texts(failed).slice(0, 2)).toEqual(texts(second));
    // `a.md` entrou; `b.md` continua, uma vez só.
    const third = run(second, [web], { imported_notes: 1, projects: [project('web', ['b.md'])] });
    expect(texts(third)).toEqual([said('app/c.md'), said('web/b.md')]);

    // O projeto que não abre vem sem id e só segura as origens dele.
    const lost = group('perdido', ['.claude'], 1, 0);
    const mixed = run(first, [web, lost], { imported_notes: 1, projects: [project('web', []),
      { project_id: '', project_label: 'perdido', imported: 0, skipped: 0, batch: '', error: 'vínculo' }] });
    expect(texts(mixed)).toEqual([m.mobile_memory_claude_failed({ projects: 'perdido' })]);

    // Cada origem que sumiu tem o seu aviso; a mesma, de novo, não repete.
    const gone = (was: LeftOut[][], g: MemoryClaudeGroup) => run(was, [g], { imported_notes: 0, projects: [], missing_sources: [g.sources[0].source_id] });
    expect(gone(gone([], web), app).flat().map((x) => x.sources)).toEqual([['.claude/web'], ['.claude/app']]);
    expect(gone(gone([], web), web)).toHaveLength(1);
  });

  it('desfazer de novo só o lote que falhou ou deixou cópia para trás', () => {
    const targets = ['a', 'b', 'c'].map((batch) => ({ place: 'pessoal' as const, batch }));
    const done = { status: 'fulfilled' as const, value: { undone: true as const } };
    expect(undoLeft(targets, [done, done, done])).toEqual([]);
    const partial = undoLeft(targets, [done, { status: 'rejected', reason: new Error('rede') },
      { status: 'fulfilled', value: { undone: true, not_restored: ['notes/x'] } }]);
    expect(partial.map((t) => t.batch)).toEqual(['b', 'c']);
    const missing = m.memory_undo_not_restored({ notes: 'notes/x' });
    expect(undoText(partial)).toContain(missing);
    // Cada lote leva o motivo dele: resolvido um, sobra só o texto do outro.
    expect(undoText(partial.slice(1))).toBe(missing);
    expect(undoText(partial.slice(0, 1))).not.toContain(missing);
  });

  it('lugares para colar ou exportar: camadas e depois os projetos', () => {
    const targets = importTargets({ projects: [{ id: 'p1', label: 'hangar', path: '/home/j/pessoal/hangar', dir: '/d', count: 1, paused: false, last_at: null }] });
    expect(targets.map((t) => t.place)).toEqual(['pessoal', 'conhecimento', 'projeto:p1']);
    expect(targets[2]).toMatchObject({ name: 'hangar', hint: '~/pessoal/hangar' });
  });
});
