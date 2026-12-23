import { describe, expect, it } from 'vitest';
import { dreamErrorText, intlLocale, type DreamConfig, type DreamProgress, type DreamProject, type DreamProjectProgress, type DreamStatus } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { arcPoint, dreamHero, heroFraction } from './dreamHeroModel';
import { usd } from './memoryPageModel';

const project = (id: string, enabled: boolean, last_error: string | null = null): DreamProject => ({
  id, name: id, machines: [], new_sessions: null, enabled, mode: 'key', last_dream_at: null, last_cost_usd: 0, last_run_id: null, last_error, needs_confirm: false,
});
const status = (projects: DreamProject[], extra: Partial<DreamStatus> = {}): DreamStatus => ({
  private_memory: true, projects, month: { month: '', key_usd: 0, account_usd: 0 }, running: null, suggestions: [], last_round_at: null, ...extra,
});
const config = (extra: Partial<DreamConfig> = {}) => ({ enabled: true, hour: '03:00', user_memory: false, ...extra }) as DreamConfig;
const step = (id: string, extra: Partial<DreamProjectProgress> = {}): DreamProjectProgress => ({
  id, name: id, status: 'done', calls_total: 2, calls_done: 2, cost_usd: 0, error: null, notes: null, ...extra,
});
const round = (projects: DreamProjectProgress[], current: number | null = null): DreamProgress => ({
  run_id: 'r1', started_at: '2026-12-01T03:00:00Z', last_activity_at: '2026-12-01T03:01:00Z', spent_usd: 0.5, stopping: false, current, projects,
});
const hero = (s: DreamStatus, live: { progress?: DreamProgress; finished?: DreamProgress } = {}, c = config()) =>
  dreamHero({ status: s, config: c, progress: live.progress ?? null, finished: live.finished ?? null });

describe('topo da aba Sonho', () => {
  it('sem projeto ligado nada vai sonhar, mesmo com horário marcado', () => {
    expect(hero(status([project('a', false)])).kind).toBe('none');
    expect(hero(status([])).kind).toBe('none');
    // Servidor sem memória privada ainda sonha com o arquivo global de preferências.
    expect(hero(status([], { private_memory: false }), {}, config({ user_memory: true })).kind).toBe('idle');
  });

  it('parado, diz quantos sonham, a hora (só com o sonho da noite ligado) e a última falha', () => {
    expect(hero(status([project('a', true), project('b', false)]))).toEqual({ kind: 'idle', on: 1, hour: '03:00', problem: '' });
    expect(hero(status([project('a', true)]), {}, config({ enabled: false }))).toMatchObject({ hour: null });
    const broken = hero(status([project('a', true, 'dream_no_credit'), project('b', false, 'dream_timeout')]));
    expect(broken).toMatchObject({ kind: 'idle', problem: `a: ${dreamErrorText('dream_no_credit')}` });
  });

  it('sonhando, o andamento anda com os projetos que contam', () => {
    const progress = round([step('old', { status: 'skipped' }), step('a'), step('beta', { status: 'reading', calls_done: 0 })], 2);
    const live = hero(status([project('a', true)]), { progress });
    expect(live).toMatchObject({ kind: 'running', fraction: 0.5, stopping: false });
    expect(live.kind === 'running' && live.text).toContain('beta');
    // Servidor que só diz que está rodando também mostra o Parar.
    expect(hero(status([project('a', true)], { running: 'r1' })).kind).toBe('running');
  });

  it('projeto que falhou conta no texto como conta na barra', () => {
    const progress = round([step('a', { status: 'failed', error: 'dream_timeout' }), step('b', { status: 'queued', calls_done: 0 })]);
    expect(hero(status([project('a', true)]), { progress })).toMatchObject({
      kind: 'running', fraction: 0.5, text: m.mobile_memory_hero_running_count({ n: 2, total: 2, cost: usd(0.5, intlLocale()) }),
    });
  });

  it('terminou com o que mudou, e a falha de um projeto aparece junto', () => {
    expect(hero(status([project('a', true)]), { finished: round([step('a'), step('b')]) })).toMatchObject({ kind: 'done', run: 'r1', projects: 2, problem: '' });
    const partial = hero(status([project('a', true)]), { finished: round([step('a'), step('b', { status: 'failed', error: 'dream_timeout' })]) });
    expect(partial).toMatchObject({ kind: 'done', projects: 1, again: true, problem: `b: ${dreamErrorText('dream_timeout')}` });
  });

  it('parada pela pessoa não é erro; falha mostra o motivo real', () => {
    const on = status([project('a', true)]);
    expect(hero(on, { finished: round([step('a', { status: 'stopped', error: 'dream_stopped' })]) })).toMatchObject({ kind: 'stopped', projects: 0, problem: '' });
    // O que terminou antes do Parar continua à mão, e a falha de outro projeto aparece.
    const midway = round([step('a'), step('b', { status: 'failed', error: 'dream_no_credit' }), step('c', { status: 'stopped', error: 'dream_stopped' })]);
    expect(hero(on, { finished: midway })).toEqual({ kind: 'stopped', run: 'r1', projects: 1, problem: `b: ${dreamErrorText('dream_no_credit')}` });
    expect(hero(on, { finished: round([step('a', { status: 'failed', error: 'dream_not_logged_in' })]) }))
      .toEqual({ kind: 'error', reason: dreamErrorText('dream_not_logged_in') });
  });

  it('a lua vai de uma ponta à outra do arco', () => {
    expect(arcPoint(0).x).toBeLessThan(arcPoint(0.5).x);
    expect(arcPoint(0.5).y).toBeLessThan(arcPoint(0).y);
    expect(arcPoint(2)).toEqual(arcPoint(1));
    expect(heroFraction({ kind: 'done', run: 'r', projects: 1, cost: '', problem: '', again: true })).toBe(1);
  });
});
