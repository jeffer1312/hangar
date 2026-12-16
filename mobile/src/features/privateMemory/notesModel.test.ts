import { describe, expect, it } from 'vitest';
import type { MemoryClaudeGroup, MemoryClaudeImport } from '@hangar/core';
import {
  draftReady, draftSource, evidenceText, kindTag, moreText, placeParam, relativeFile, taughtTitle, teamFailure, usesShort, validFor,
} from './notesModel';
import { claudeImportFailures, claudeNewNotes, claudeSummary, importTargets, undoTargets } from './transferModel';

describe('lista de notas', () => {
  it('lugar da rota: camadas e projeto; o resto não abre', () => {
    expect(placeParam('pessoal')).toBe('pessoal');
    expect(placeParam('projeto:abc')).toBe('projeto:abc');
    expect(placeParam('projeto:')).toBeNull();
    expect(placeParam('equipe')).toBeNull();
    expect(placeParam(undefined)).toBeNull();
  });

  it('uso curto e o "Mostrar mais" com o teto da busca', () => {
    expect(usesShort(14)).toBe('Lida 14×');
    expect(usesShort(0)).toBe('nunca usada');
    expect(moreText(5, 318)).toBe('Mostrar mais · 5 de 318');
    expect(moreText(30, 100, true)).toBe('Mostrar mais · 30 de pelo menos 100');
  });

  it('tipo da nota com o tom da etiqueta', () => {
    expect(kindTag('decision')).toEqual({ text: 'Decisão', tone: 'accent' });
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
  it('de onde veio: conversa, importação, texto livre e nada', () => {
    expect(evidenceText(JSON.stringify({ provider: 'codex', conversation: 'hangar-x', first: 'a', last: 'b', sources: [] })))
      .toBe('conversa hangar-x · Codex');
    expect(evidenceText('Importação 20261216')).toBe('importada · lote 20261216');
    expect(evidenceText('AGENTS.md')).toBe('AGENTS.md');
    expect(evidenceText('{torto')).toBe('{torto');
    expect(evidenceText(null)).toBe('você escreveu');
  });

  it('arquivo relativo à pasta do lugar; fora dela, com ~', () => {
    expect(relativeFile('/home/j/.hangar/memory/private/hangar/decisions/x.md', '/home/j/.hangar/memory/private/hangar/'))
      .toBe('decisions/x.md');
    expect(relativeFile('/home/j/outro/x.md', '/srv/memory')).toBe('~/outro/x.md');
  });

  it('para quem vale, por lugar', () => {
    expect(validFor('projeto:a', 'hangar')).toBe('agentes no projeto hangar');
    expect(validFor('pessoal', 'x')).toBe('todo agente, em todo projeto');
  });
});

describe('equipe', () => {
  it('quem preparou o rascunho e quando dá para publicar', () => {
    expect(draftSource(null)).toBe('você preparou');
    expect(draftSource('claude')).toBe('Claude preparou a partir de uma nota');
    expect(draftReady({ title: 'T', body: 'B', rationale: ' ' })).toBe(false);
    expect(draftReady({ title: 'T', body: 'B', rationale: 'R' })).toBe(true);
  });

  it('erro da equipe pelo código', () => {
    expect(teamFailure({ code: 'memory_invalid' })).toBe('Confira os campos, o tamanho do texto e se há conteúdo privado.');
    expect(teamFailure({ status: 403 })).toBe('Confira o vínculo e peça acesso ao administrador do projeto.');
    expect(teamFailure(new Error('x'))).toBe('Não foi possível confirmar a ação. Atualize antes de tentar novamente.');
  });
});

describe('trazer e levar', () => {
  const group = (id: string, accounts: string[], total: number, existing: number): MemoryClaudeGroup => ({
    project_id: id, project_label: id, total_notes: total, existing_notes: existing,
    sources: accounts.map((account) => ({ source_id: `${account}/${id}`, account, folder: id, label: id, project_label: id, note_count: total, matches_current: false })),
  });

  it('resumo conta projetos e contas distintas; nota nova é o que ainda não está aqui', () => {
    const groups = [group('hangar', ['.claude', '.claude-trabalho'], 48, 12), group('web', ['.claude-trabalho'], 6, 6)];
    expect(claudeSummary(groups)).toBe('2 projetos em 2 contas');
    expect(claudeSummary([groups[1]])).toBe('1 projeto em 1 conta');
    expect(claudeNewNotes(groups[0])).toBe(36);
    expect(claudeNewNotes({ total_notes: 3, existing_notes: 5 })).toBe(0);
  });

  it('desfazer só o que entrou num projeto resolvido; falhas numa frase', () => {
    const result: MemoryClaudeImport = {
      imported_notes: 4,
      projects: [
        { project_id: 'a', project_label: 'hangar', imported: 4, skipped: 0, batch: 'b1' },
        { project_id: '', project_label: 'perdido', imported: 0, skipped: 0, batch: '', error: 'sem pasta' },
        { project_id: 'c', project_label: 'web', imported: 0, skipped: 2, batch: 'b3' },
      ],
      missing_sources: ['x'],
    };
    expect(undoTargets(result)).toEqual([{ project: 'a', batch: 'b1' }]);
    expect(claudeImportFailures(result)).toBe('Não entrou: perdido. Pastas que sumiram do disco ficaram de fora: 1.');
    expect(claudeImportFailures({ imported_notes: 1, projects: [] })).toBe('');
  });

  it('lugares para colar ou exportar: camadas e depois os projetos', () => {
    const targets = importTargets({ projects: [{ id: 'p1', label: 'hangar', path: '/home/j/pessoal/hangar', dir: '/d', count: 1, paused: false, last_at: null }] });
    expect(targets.map((t) => t.place)).toEqual(['pessoal', 'conhecimento', 'projeto:p1']);
    expect(targets[2]).toMatchObject({ name: 'hangar', hint: '~/pessoal/hangar' });
  });
});
