import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import type { MemoryProject } from '@hangar/core';
import {
  WRITERS, activityTime, capFillPercent, filterProjects, linkState, machinesToCheck, projectHint, writerAvailable, writerMode, writerModels, writerOf,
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

it('linha do projeto diz qual nota não pôde ser lida sem esconder a pausa', () => {
  const plain = project('a', 'app', '/srv/app');
  const broken = { ...plain, unreadable: [{ id: 'notes/x', reason: 'no_header' }] };
  const problem = m.memory_unreadable_one({ notes: 'notes/x' });
  expect(projectHint(plain, false)).toBeUndefined();
  expect(projectHint(plain, true)).toBe('/srv/app');
  expect(projectHint(broken, false)).toBe(problem);
  const refused = { ...plain, refused: [{ id: 'notes/y', reason: 'io' }] };
  expect(projectHint(refused, false)).toBe(m.memory_refused_one({ notes: `notes/y (${m.memory_refused_io()})` }));
  expect(projectHint({ ...broken, paused: true }, false)).toBe(`${problem} · ${m.mobile_memory_project_paused({ where: '/srv/app' })}`);
});

it('máquina: aguardando o aceite, notas esperando ou em dia', () => {
  expect(linkState({ approved: false, pending: 0, problem: null })).toEqual({ text: m.mobile_memory_machine_waiting_approval(), tone: 'warn' });
  expect(linkState({ approved: false, pending: 0, problem: 'approval' })).toEqual({ text: m.mobile_memory_machine_problem(), tone: 'warn' });
  expect(linkState({ approved: true, pending: 4, problem: 'offline' })).toEqual({ text: m.mobile_memory_machine_pending({ n: 4 }), tone: 'warn' });
  expect(linkState({ approved: true, pending: 4, problem: 'refused' })).toEqual({ text: m.mobile_memory_machine_problem(), tone: 'warn' });
  expect(linkState({ approved: true, pending: 0, problem: null })).toEqual({ text: m.mobile_memory_machine_ok(), tone: 'ok' });
  // Confirmada, mas com nota recusada lá: não está em dia.
  expect(linkState({ approved: true, pending: 0, problem: null, refused: 2 })).toEqual({ text: m.mobile_memory_machine_left_out({ n: 2 }), tone: 'warn' });
  // Desligada sem nada pendente está em dia; chave recusada não.
  const links = [{ approved: true, pending: 0, problem: 'offline' }, { approved: true, pending: 0, problem: 'key' }, { approved: false, pending: 0, problem: null }];
  expect(links.map((link) => linkState(link).tone)).toEqual(['ok', 'warn', 'warn']);
  expect(machinesToCheck(links)).toBe(2);
});

describe('atividade', () => {
  it('hora no dia de hoje; ontem pelo nome', () => {
    const now = new Date(2026, 11, 16, 15, 0);
    expect(activityTime(new Date(2026, 11, 16, 1, 2).getTime() / 1000, now)).toBe('01:02');
    expect(activityTime(new Date(2026, 11, 15, 23, 0).getTime() / 1000, now)).toBe(m.memory_page_yesterday());
  });
});

it('barra do teto do mês: teto zero fica vazia em vez de largura inválida, e gasto acima do teto não passa de cheia', () => {
  expect(capFillPercent(3, 0)).toBe(0);
  expect(capFillPercent(0, 0)).toBe(0);
  expect(capFillPercent(1, 4)).toBe(25);
  expect(capFillPercent(9, 4)).toBe(100);
});
