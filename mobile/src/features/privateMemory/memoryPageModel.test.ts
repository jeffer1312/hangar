import { describe, expect, it } from 'vitest';
import type { MemoryProject } from '@hangar/core';
import {
  WRITERS, activityLine, activityTime, filterProjects, linkState, tildePath, writerAvailable, writerMode, writerModels, writerOf,
} from './memoryPageModel';

const project = (id: string, label: string, path?: string): MemoryProject =>
  ({ id, label, path, dir: `/srv/memory/${id}`, count: 1, paused: false, last_at: null });

describe('quem anota', () => {
  it('cada bloco grava um modo que acende o mesmo bloco', () => {
    for (const id of WRITERS) expect(writerOf(writerMode(id))).toBe(id);
    expect(writerMode('codex')).toEqual({ harness: { provider: 'codex' } });
  });

  it('conta de um provedor acende o bloco dele e a chave de API escolhida, o da Anthropic', () => {
    expect(writerOf({ account: { provider: 'claude', account: 'trabalho' } })).toBe('claude');
    expect(writerOf('api')).toBe('dream_api');
  });

  it('servidor que não informa os modos novos só oferece sessão e ninguém', () => {
    expect(WRITERS.filter((id) => writerAvailable(id, {}))).toEqual(['session', 'manual']);
    expect(writerAvailable('openrouter', { openrouter_available: true })).toBe(true);
  });

  it('modelo vem da lista de quem anota; sessão e ninguém ficam sem a linha', () => {
    const summary_models = { claude: [{ id: 'haiku', label: 'Haiku' }], api: [{ id: 'sonnet', label: 'Sonnet' }] };
    expect(writerModels({ summary: 'session', summary_models })).toBeNull();
    expect(writerModels({ summary: { account: { provider: 'claude', account: 'x' } }, summary_models })).toEqual([{ id: 'haiku', label: 'Haiku' }]);
    expect(writerModels({ summary: 'api', summary_models })).toEqual([{ id: 'sonnet', label: 'Sonnet' }]);
    expect(writerModels({ summary: 'openrouter', summary_models })).toEqual([]);
  });
});

it('filtro de projetos casa nome ou pasta, sem diferenciar maiúsculas', () => {
  const all = [project('a', 'hangar', '/home/j/pessoal/hangar'), project('b', 'promedico-web', '/home/j/sistemas/web'), project('c', 'sem-pasta')];
  expect(filterProjects(all, '  HANG ').map((p) => p.id)).toEqual(['a']);
  expect(filterProjects(all, 'sistemas').map((p) => p.id)).toEqual(['b']);
  expect(filterProjects(all, '').map((p) => p.id)).toEqual(['a', 'b', 'c']);
});

it('máquina: aguardando o aceite, notas esperando ou em dia', () => {
  expect(linkState({ approved: false, pending: 0, problem: null })).toEqual({ text: 'aguardando', tone: 'warn' });
  expect(linkState({ approved: true, pending: 4, problem: 'offline' })).toEqual({ text: '4 esperando', tone: 'warn' });
  expect(linkState({ approved: true, pending: 0, problem: null })).toEqual({ text: 'em dia', tone: 'ok' });
});

describe('atividade', () => {
  it('consulta do agente diz o que buscou e quanto achou', () => {
    expect(activityLine({ at: 1, kind: 'agent_search', provider: 'codex', title: 'token de pareamento', hits: 2 }))
      .toEqual({ lead: 'Codex consultou', sep: ' ', rest: '“token de pareamento” · achou 2' });
    expect(activityLine({ at: 1, kind: 'agent_search', provider: 'claude', title: 'x', hits: 0 }).rest).toBe('“x” · não achou nada');
  });

  it('rodada do sonho traz o projeto e o que mudou, quando a lista de rodadas tem a rodada', () => {
    const runs = [{ run_id: 'r1', at: 1, projects: 1, cost_usd: 0.1, notes: { new: 3, changed: 5, removed: 0 } }];
    expect(activityLine({ at: 1, kind: 'dream', project_label: 'hangar', run_id: 'r1' }, runs))
      .toEqual({ lead: 'Sonhou', sep: ' · ', rest: 'hangar: 3 notas novas, 5 notas mudaram' });
    expect(activityLine({ at: 1, kind: 'dream', project_label: 'hangar', run_id: 'outra' }, runs).rest).toBe('hangar');
  });

  it('agente desconhecido aparece pelo nome cru, não como Claude', () => {
    expect(activityLine({ at: 1, kind: 'agent_save', provider: 'novo-agente', title: 'Nota' }).lead).toBe('novo-agente guardou');
    expect(activityLine({ at: 1, kind: 'owner_taught', title: 'Nota' })).toEqual({ lead: 'Você ensinou', sep: ' ', rest: '“Nota”' });
  });

  it('hora no dia de hoje; ontem pelo nome', () => {
    const now = new Date(2026, 11, 16, 15, 0);
    expect(activityTime(new Date(2026, 11, 16, 1, 2).getTime() / 1000, now)).toBe('01:02');
    expect(activityTime(new Date(2026, 11, 15, 23, 0).getTime() / 1000, now)).toBe('ontem');
  });
});

it('pasta da casa vira ~ em Linux, macOS e Windows', () => {
  expect(tildePath('/home/jefferson/pessoal/hangar')).toBe('~/pessoal/hangar');
  expect(tildePath('/Users/ana')).toBe('~');
  expect(tildePath('C:\\Users\\ana\\proj')).toBe('~\\proj');
  expect(tildePath('/srv/hangar')).toBe('/srv/hangar');
});
