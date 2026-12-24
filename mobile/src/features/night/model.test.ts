import { describe, expect, it } from 'vitest';
import type { AggSession, NightSession, NightView } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { nextSkew, nightClosing, nightClosingFailed, nightDates, nightDayLabel, nightDeadline, nightKept, nightLeftOut, nightListed, nightMergeAll, nightMergeLabel, nightOn, nightOtherOptions, nightPlaces, nightRowKey, nightRows, nightSessionsLabel,
  nightStarts, nightStops, nightTonight, reportToOpen, ringArcs, type NightMachine } from './model';

const NOW = 1_800_000_000;
const MS = NOW * 1000;
const session = (name: string, more: Partial<NightSession> = {}): NightSession =>
  ({ name, included: true, can_merge: false, deadline: null, recommended: false, ...more });
const view = (more: Partial<NightView> = {}): NightView =>
  ({ on: false, id: null, started_at: null, ends_at: null, now: NOW, sessions: [], unseen: null, closing: false, closing_failed: false, ...more });
const lit = (more: Partial<NightView> = {}) => view({ on: true, id: 'n-1', started_at: NOW - 60, ends_at: NOW + 3600, ...more });
const machine = (serverId: string, more: Partial<NightMachine> = {}): NightMachine =>
  ({ serverId, status: 'ok', view: view(), error: null, skew: 0, ...more });

describe('a noite em curso', () => {
  it('latência não mexe no relógio da máquina; diferença de verdade mexe', () => {
    expect(nextSkew(null, { now: NOW + 100 }, MS)).toBe(100);
    expect(nextSkew(100, { now: NOW + 101 }, MS)).toBe(100);
    expect(nextSkew(100, { now: NOW + 160 }, MS)).toBe(160);
  });

  it('máquina que sumiu ligada conta só até a hora de fim, no relógio dela', () => {
    const gone = machine('a', { status: 'offline', view: lit({ ends_at: NOW + 100 }), skew: 50 });
    expect(nightOn(gone, MS)).toBe(true);
    expect(nightOn(gone, (NOW + 51) * 1000)).toBe(false);
  });

  it('estado ilegível mostra ligado, e a máquina com hora de fim fala pela noite', () => {
    const unreadable = machine('a', { view: view({ on: true }) });
    expect(nightTonight([unreadable], MS)).toMatchObject({ endsAt: null });
    const other = machine('b', { view: lit({ sessions: [session('x'), session('y', { included: false })] }) });
    expect(nightTonight([unreadable, other], MS)).toMatchObject({ id: 'n-1', endsAt: NOW + 3600, sessions: 1 });
  });

  it('fora da noite em curso só está quem responde desligada enquanto outra segue ligada', () => {
    const [on, off] = [machine('a', { view: lit() }), machine('b')];
    expect([on, off].map((item) => nightLeftOut(item, [on, off], MS))).toEqual([false, true]);
    expect(nightLeftOut(off, [off], MS)).toBe(false);
  });

  it('a hora de fim é a de quem respondeu, não a leitura guardada da máquina que caiu', () => {
    const gone = machine('a', { status: 'offline', view: lit() });
    const changed = machine('b', { view: lit({ ends_at: NOW + 7200 }) });
    expect(nightTonight([gone, changed], MS)).toMatchObject({ endsAt: NOW + 7200 });
    expect(nightTonight([gone], MS)).toMatchObject({ endsAt: NOW + 3600 });
  });

  it('prazo da pergunta vira o relógio do aparelho; sessão de fora não conta', () => {
    const sessions = [session('dentro', { deadline: NOW + 130, recommended: true }), session('fora', { included: false, deadline: NOW + 130 }), session('livre')];
    const machines = [machine('a', { view: lit({ sessions }), skew: 10 })];
    expect(nightDeadline(machines, 'a', 'dentro')).toEqual({ at: NOW + 120, recommended: true });
    expect(nightDeadline(machines, 'a', 'fora')).toBeNull();
    expect(nightDeadline(machines, 'a', 'livre')).toBeNull();
    expect(nightDeadline(machines, 'b', 'dentro')).toBeNull();
  });
});

describe('relatório que abre sozinho', () => {
  const unseen = machine('a', { view: view({ unseen: 'n-1' }) });
  it('abre o que ninguém viu, uma vez neste aparelho', () => {
    expect(reportToOpen([unseen], [], MS)).toBe('n-1');
    expect(reportToOpen([unseen], ['n-1'], MS)).toBeNull();
  });
  it('espera o modo desligar em todas e o relatório das outras sair', () => {
    expect(reportToOpen([unseen, machine('b', { view: lit() })], [], MS)).toBeNull();
    expect(reportToOpen([unseen, machine('b', { view: view({ closing: true }) })], [], MS)).toBeNull();
  });
  it('máquina que caiu ligada, com a hora já passada, ou fechando a noite não segura o relatório', () => {
    const gone = machine('b', { status: 'offline', view: lit({ ends_at: NOW - 60 }) });
    const cut = machine('c', { status: 'offline', view: view({ closing: true }) });
    expect(reportToOpen([unseen, gone, cut], [], MS)).toBe('n-1');
    expect(nightClosing([cut])).toBe(false);
  });
});

describe('desligar', () => {
  it('vai a quem está ligada, a quem respondeu com erro e a quem não fecha o relatório; o resto fica de fora', () => {
    const stuck = machine('d', { view: view({ closing: true, closing_failed: true }) });
    const machines = [machine('a', { view: lit() }), machine('b'), machine('c', { status: 'failed', view: null }), stuck,
      machine('e', { view: view({ closing: true }) }), machine('f', { status: 'old', view: null })];
    expect(nightStops(machines, MS).map((item) => item.serverId)).toEqual(['a', 'c', 'd']);
    expect(nightClosingFailed([stuck])).toBe(true);
    expect(nightClosingFailed([machine('e', { view: view({ closing: true }) })])).toBe(false);
  });
});

describe('o que vai no pedido', () => {
  const sessions = [session('um'), session('dois', { can_merge: true }), session('tres', { included: false })];
  const edits = { [nightRowKey('a', 'um')]: { canMerge: true }, [nightRowKey('a', 'dois')]: { included: false } };

  it('o que a pessoa marcou vale sobre a leitura, e sessão fora do modo não leva merge', () => {
    const rows = nightRows(machine('a', { view: view({ sessions }) }), edits);
    expect(rows).toEqual([{ name: 'um', included: true, canMerge: true }, { name: 'dois', included: false, canMerge: false }, { name: 'tres', included: false, canMerge: false }]);
    expect(nightSessionsLabel(rows)).toBe(m.night_sessions_but({ count: 2 }));
    expect(nightMergeLabel(rows, false)).toBe('1');
    expect(nightSessionsLabel([])).toBe(m.night_sessions_none());
  });

  it('só máquina que responde recebe, as já ligadas primeiro, todas com a mesma noite', () => {
    const starts = nightStarts([machine('a', { view: view({ sessions }) }), machine('b', { status: 'old', view: null }), machine('c', { view: lit() }),
      machine('d', { status: 'offline' })], edits, 'n-9', NOW + 600, null);
    expect(starts.map((item) => item.serverId)).toEqual(['c', 'a']);
    for (const { start } of starts) expect(start).toMatchObject({ id: 'n-9', ends_at: NOW + 600, notify: false });
    expect(starts[1].start).toMatchObject({ excluded: ['dois', 'tres'], can_merge: ['um'] });
  });

  it('a chave de todas vai à parte da escolha de cada uma e não vale no servidor que não a conhece', () => {
    const sessions = [session('um', { can_merge: true }), session('dois'), session('fora', { included: false })];
    const starts = nightStarts([machine('nova', { view: view({ sessions, merge_all: false }) }), machine('antiga', { view: view({ sessions }) })], {}, 'n-9', NOW + 600, true);
    expect(starts.map(({ start }) => [start.merge_all, start.can_merge])).toEqual([[true, ['um']], [false, ['um']]]);
  });

  it('um ajuste que não é da chave deixa cada máquina com a que tem', () => {
    const starts = nightStarts([machine('a', { view: lit({ merge_all: true }) }), machine('b', { view: lit({ merge_all: false }) })], {}, 'n-1', NOW + 600, null);
    expect(starts.map(({ start }) => start.merge_all)).toEqual([true, false]);
  });

  it('sem mexer aqui, a chave de todas é a da noite em curso', () => {
    const night = [machine('a', { view: lit({ merge_all: true }) }), machine('b')];
    expect(nightMergeAll([...night.slice(1), machine('c', { view: lit({ merge_all: false }) }), machine('caiu', { status: 'offline', view: lit({ merge_all: true }) })], null, MS)).toBe(false);
    expect([nightMergeAll(night, null, MS), nightMergeAll(night, false, MS), nightMergeAll([machine('b', { view: view({ merge_all: true }) })], null, MS)]).toEqual([true, false, false]);
  });
});

describe('a lista de sessões', () => {
  const listed = (name: string, last_activity: number | null, more: Partial<AggSession> = {}) =>
    ({ serverId: 'a', name, state: 'idle', last_activity, ...more }) as AggSession;
  const row = (name: string, more: object = {}) => ({ name, included: true, canMerge: false, ...more });
  const names = (rows: { name: string }[]) => rows.map((item) => item.name);

  it('as mais recentes vêm primeiro, sem as ocultas nem as que a lista não mostra', () => {
    const shown = [listed('velha', 10), listed('nova', 30), listed('oculta', 40, { hidden_from_list: true })];
    const places = nightPlaces([...shown, listed('sub', 50)], shown);
    expect(names(nightListed('a', ['velha', 'oculta', 'sub', 'nova'].map((name) => row(name)), places))).toEqual(['nova', 'velha']);
  });

  it('a oculta com merge liberado ou fora do modo continua à vista, no fim', () => {
    const all = [listed('nova', 30), ...['merge', 'fora', 'nada'].map((name) => listed(name, 90, { hidden_from_list: true }))];
    const places = nightPlaces(all, all);
    const rows = [row('merge', { canMerge: true }), row('fora', { included: false }), row('nada'), row('nova')];
    expect(names(nightListed('a', rows, places))).toEqual(['nova', 'merge', 'fora']);
  });

  it('desfazer o ajuste de uma oculta não a tira da tela aberta', () => {
    const all = [listed('nova', 30), listed('oculta', 90, { hidden_from_list: true })];
    const places = nightKept(nightPlaces(all, all), nightRowKey('a', 'oculta'));
    expect(names(nightListed('a', [row('oculta'), row('nova')], places))).toEqual(['nova', 'oculta']);
  });

  it('a sessão que a lista ainda não conhece aparece', () => {
    const other = [listed('nova', 1, { hidden_from_list: true })];
    expect(names(nightListed('b', [row('nova')], nightPlaces(other, other)))).toEqual(['nova']);
  });
});

describe('relatório', () => {
  it('os arcos do anel cabem numa volta, sem os zerados', () => {
    const arcs = ringArcs([3, 0, 1]);
    expect(arcs.map((arc) => arc.index)).toEqual([0, 2]);
    expect(arcs[0].sweep).toBeGreaterThan(arcs[1].sweep);
    expect(arcs[0].from + arcs[0].sweep).toBeLessThan(arcs[1].from);
    expect(arcs[1].from + arcs[1].sweep).toBeLessThan(1);
    expect(ringArcs([0, 5, 0])).toEqual([{ index: 1, from: 0, sweep: 1 }]);
    expect(ringArcs([0, 0, 0])).toEqual([]);
  });

  it('trocar oferece as outras opções, sem a que está valendo', () => {
    expect(nightOtherOptions(['a', 'b', 'c'], 'a', null)).toEqual(['b', 'c']);
    expect(nightOtherOptions(['a', 'b', 'c'], 'a', 'b')).toEqual(['a', 'c']);
  });

  it('hoje, amanhã e ontem contam o dia do calendário, não 24 horas', () => {
    const now = new Date(2026, 5, 10, 23, 50);
    expect(nightDayLabel(new Date(2026, 5, 10, 23, 55), now)).toBe(m.night_today());
    expect(nightDayLabel(new Date(2026, 5, 11, 6, 0), now)).toBe(m.night_tomorrow());
    expect(nightDayLabel(new Date(2026, 5, 9, 1, 0), now)).toBe(m.night_yesterday());
  });

  it('a noite que passa da meia-noite diz os dois dias', () => {
    const at = (day: number, hour: number) => new Date(2026, 5, day, hour).getTime() / 1000;
    const both = nightDates({ started_at: at(10, 23), ended_at: at(11, 6) });
    expect(both).toContain('10');
    expect(both).toContain('11');
    expect(nightDates({ started_at: at(10, 1), ended_at: at(10, 6) })).not.toContain('11');
  });
});
