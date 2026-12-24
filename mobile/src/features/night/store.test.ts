import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { NightAction, NightJoined, NightReport, NightStart, NightView, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

const h = vi.hoisted(() => ({ servers: [] as unknown[], getNight: vi.fn(), startNight: vi.fn(), stopNight: vi.fn(), getNightReports: vi.fn(), actOnNight: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(),
  getNight: h.getNight, startNight: h.startNight, stopNight: h.stopNight, getNightReports: h.getNightReports, actOnNight: h.actOnNight }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers: h.servers }) } }));

import { nightRowKey } from './model';
import { _resetNightForTests, actNight, editNightSession, loadNightReports, nightActKey, pickNightEnd, refreshNight, seeNight, setNightMergeAll, turnOffNight, turnOnNight, updateNight, useNight } from './store';

const NOW = 1_800_000_000;
const END = NOW + 6 * 3600;
const server = (id: string, more: object = {}) => ({ id, label: id, baseUrl: `http://${id}.test`, token: 'token', ...more });
const refusal = (status: number, text: string) => Object.assign(new Error(`${status}: ${text}`), { status });
const view = (more: Partial<NightView> = {}): NightView => ({ on: false, id: null, started_at: null, ends_at: null, now: NOW,
  sessions: [{ name: 'trabalho', included: true, can_merge: false, deadline: null, recommended: false }], unseen: null, closing: false, closing_failed: false, ...more });
const lit = (start: Pick<NightStart, 'id' | 'ends_at'>) => view({ on: true, id: start.id, started_at: NOW, ends_at: start.ends_at });
const report = (id: string, more: Partial<NightReport> = {}): NightReport =>
  ({ id, started_at: NOW, ended_at: END, seen: false, waiting: [], choices: [], finished: [], working: [], ...more });
const machine = (id: string) => useNight.getState().machines.find((item) => item.serverId === id);
/** Os pedidos de ligar, por máquina, na ordem. */
const starts = () => h.startNight.mock.calls.map(([to, start]) => ({ to: (to as Server).id, start: start as NightStart }));

beforeEach(() => {
  vi.useFakeTimers({ now: NOW * 1000 });
  _resetNightForTests();
  h.servers = [server('a'), server('b'), server('c')];
  for (const call of [h.getNight, h.startNight, h.stopNight, h.getNightReports, h.actOnNight]) call.mockReset();
  h.getNight.mockImplementation(async () => view());
  h.startNight.mockImplementation(async (_to: Server, start: NightStart) => lit(start));
  h.stopNight.mockImplementation(async () => view({ closing: true }));
});
afterEach(() => { vi.useRealTimers(); });

describe('ligar', () => {
  it('a mesma noite vai a todas e o aviso do fim fica com uma só', async () => {
    await refreshNight();
    expect(await turnOnNight(END)).toBe(true);
    expect(starts().map((item) => item.to).sort()).toEqual(['a', 'b', 'c']);
    expect(new Set(starts().map((item) => item.start.id)).size).toBe(1);
    expect(starts().filter((item) => item.start.notify)).toHaveLength(1);
  });

  it('a que falha diz o motivo, não aparece ligada e não esconde as que ligaram', async () => {
    h.startNight.mockImplementation(async (to: Server, start: NightStart) => { if (to.id === 'a') throw refusal(500, 'disco cheio'); return lit(start); });
    await refreshNight();
    expect(await turnOnNight(END)).toBe(true);
    expect(useNight.getState().failures).toEqual([{ serverId: 'a', error: 'disco cheio' }]);
    expect(machine('a')?.view?.on).toBe(false);
    expect([machine('b')?.view?.on, machine('c')?.view?.on]).toEqual([true, true]);
    // O aviso passa para a primeira que aceitou.
    expect(starts().filter((item) => item.to !== 'a' && item.start.notify)).toHaveLength(1);
  });

  it('resposta perdida com o modo já ligado lá não gera um segundo aviso do fim', async () => {
    await refreshNight();
    h.startNight.mockImplementation(async (to: Server, start: NightStart) => {
      if (to.id !== 'a') return lit(start);
      h.getNight.mockImplementation(async () => lit(start));
      throw new Error('rede');
    });
    expect(await turnOnNight(END)).toBe(true);
    expect(starts().filter((item) => item.start.notify).map((item) => item.to)).toEqual(['a']);
    expect(machine('a')?.view?.on).toBe(true);
  });

  it('nenhuma ligou: devolve falso e guarda o que a pessoa marcou', async () => {
    h.startNight.mockRejectedValue(refusal(500, 'disco cheio'));
    await refreshNight();
    editNightSession('a', 'trabalho', { included: false });
    expect(await turnOnNight(END)).toBe(false);
    expect(useNight.getState().failures).toHaveLength(3);
    expect(useNight.getState().edits[nightRowKey('a', 'trabalho')]).toEqual({ included: false });
  });

  it('convite nunca é lido nem ligado; servidor antigo e fora do ar ficam de fora, cada um com o seu estado', async () => {
    h.servers = [server('a'), server('antiga'), server('longe'), server('convite', { invite: { id: 'x' } })];
    h.getNight.mockImplementation(async (from: Server) => {
      if (from.id === 'antiga') throw refusal(404, 'Not Found');
      if (from.id === 'longe') throw new Error('rede');
      return view();
    });
    await refreshNight();
    expect(useNight.getState().machines.map((item) => [item.serverId, item.status])).toEqual([['a', 'ok'], ['antiga', 'old'], ['longe', 'offline']]);
    await turnOnNight(END);
    expect(starts().map((item) => item.to)).toEqual(['a']);
    expect(useNight.getState().failures).toEqual([]);
  });

  it('leitura que começou antes de ligar não apaga o ligado', async () => {
    await refreshNight();
    const answers: ((value: NightView) => void)[] = [];
    h.getNight.mockImplementation(() => new Promise<NightView>((resolve) => { answers.push(resolve); }));
    const reading = refreshNight();
    await turnOnNight(END);
    answers.forEach((answer) => answer(view()));
    await reading;
    expect(machine('a')?.view?.on).toBe(true);
  });
});

describe('liberar merge de todas', () => {
  const sessions = ['um', 'dois'].map((name) => ({ name, included: true, can_merge: name === 'um', deadline: null, recommended: false }));
  beforeEach(() => {
    h.servers = [server('a')];
    h.getNight.mockImplementation(async () => view({ sessions, merge_all: false }));
    h.startNight.mockImplementation(async (_to: Server, start: NightStart) => ({ ...lit(start), sessions, merge_all: start.merge_all }));
  });

  it('desligar a chave devolve a escolha de cada uma', async () => {
    await refreshNight();
    setNightMergeAll(true);
    await turnOnNight(END);
    setNightMergeAll(false);
    await vi.waitFor(() => expect(useNight.getState().busy).toBeNull());
    expect(starts().map(({ start }) => [start.merge_all, start.can_merge])).toEqual([[true, ['um']], [false, ['um']]]);
  });

  it('tirar uma de todas deixa as outras liberadas', async () => {
    await refreshNight();
    setNightMergeAll(true);
    editNightSession('a', 'um', { canMerge: false });
    await turnOnNight(END);
    expect(starts()[0].start).toMatchObject({ merge_all: false, can_merge: ['dois'] });
  });
});

describe('com o modo ligado', () => {
  it('desmarcar uma sessão atualiza a mesma noite, com um aviso só', async () => {
    await refreshNight();
    await turnOnNight(END);
    const { id } = starts()[0].start;
    h.startNight.mockClear();
    editNightSession('b', 'trabalho', { included: false });
    await vi.waitFor(() => expect(useNight.getState().busy).toBeNull());
    expect(starts()).toHaveLength(3);
    for (const { start } of starts()) expect(start).toMatchObject({ id, ends_at: END });
    expect(starts().filter((item) => item.start.notify)).toHaveLength(1);
    expect(starts().find((item) => item.to === 'b')?.start.excluded).toEqual(['trabalho']);
  });

  it('ajuste não religa a máquina que saiu da noite', async () => {
    await refreshNight();
    await turnOnNight(END);
    const { id } = starts()[0].start;
    h.getNight.mockImplementation(async (from: Server) => (from.id === 'c' ? view() : lit({ id, ends_at: END })));
    await refreshNight();
    h.startNight.mockClear();
    editNightSession('a', 'trabalho', { included: false });
    await vi.waitFor(() => expect(useNight.getState().busy).toBeNull());
    expect(starts().map((item) => item.to).sort()).toEqual(['a', 'b']);
    expect(starts()[0].start.known).toEqual(['trabalho']);
  });

  it('ajuste recusado pela primeira máquina passa o aviso do fim a outra', async () => {
    await refreshNight();
    await turnOnNight(END);
    h.getNight.mockImplementation(async () => lit(starts()[0].start));
    h.startNight.mockImplementation(async (to: Server, start: NightStart) => { if (to.id === 'a') throw refusal(500, 'disco cheio'); return lit(start); });
    const before = starts().length;
    editNightSession('b', 'trabalho', { included: false });
    await vi.waitFor(() => expect(useNight.getState().busy).toBeNull());
    expect(starts().slice(before).filter((item) => item.start.notify).map((item) => item.to)).toEqual(['a', 'b']);
  });

  it('hora nova diz qual máquina da noite não a recebeu', async () => {
    await refreshNight();
    await turnOnNight(END);
    h.getNight.mockImplementation(async (from: Server) => { if (from.id === 'a') throw new Error('rede'); return lit(starts()[0].start); });
    await refreshNight();
    pickNightEnd(300);
    await updateNight();
    expect(useNight.getState().failures.map((item) => item.serverId)).toEqual(['a']);
  });

  it('noite ligada por outro aparelho descarta o que foi marcado aqui antes dela', async () => {
    await refreshNight();
    pickNightEnd(300);
    editNightSession('a', 'trabalho', { included: false });
    h.getNight.mockImplementation(async () => lit({ id: 'n-1', ends_at: END }));
    await refreshNight();
    expect(useNight.getState()).toMatchObject({ endMinute: null, edits: {} });
  });

  it('desligar durante o envio de uma mudança espera por ele e desliga', async () => {
    await refreshNight();
    await turnOnNight(END);
    let release = () => {};
    const held = new Promise<void>((resolve) => { release = resolve; });
    h.startNight.mockImplementation(async (_to: Server, start: NightStart) => { await held; return lit(start); });
    editNightSession('a', 'trabalho', { included: false });
    const off = turnOffNight();
    expect(useNight.getState().busy).toBe('stop');
    expect(h.stopNight).not.toHaveBeenCalled();
    release();
    expect(await off).toBe(true);
    expect(h.stopNight.mock.calls.map(([to]) => (to as Server).id).sort()).toEqual(['a', 'b', 'c']);
    expect(['a', 'b', 'c'].map((id) => machine(id)?.view?.on)).toEqual([false, false, false]);
    expect(useNight.getState().busy).toBeNull();
  });

  it('máquina que passa a responder com erro segue na noite, e o Desligar a tenta e mostra a falha', async () => {
    await refreshNight();
    await turnOnNight(END);
    const down = refusal(503, 'sem leitura');
    h.getNight.mockImplementation(async (from: Server) => { if (from.id === 'a') throw down; return lit({ id: 'n-1', ends_at: END }); });
    await refreshNight();
    expect(machine('a')).toMatchObject({ status: 'failed', view: { on: true } });
    h.stopNight.mockImplementation(async (to: Server) => { if (to.id === 'a') throw down; return view({ closing: true }); });
    expect(await turnOffNight()).toBe(true);
    expect(useNight.getState().failures).toEqual([{ serverId: 'a', error: 'sem leitura' }]);
  });

  it('desligar encerra a noite cujo relatório não fecha', async () => {
    h.getNight.mockImplementation(async (from: Server) => view(from.id === 'b' ? { closing: true, closing_failed: true } : {}));
    h.stopNight.mockImplementation(async () => view());
    await refreshNight();
    expect(await turnOffNight()).toBe(true);
    expect(h.stopNight.mock.calls.map(([to]) => (to as Server).id)).toEqual(['b']);
    expect(machine('b')?.view?.closing).toBe(false);
  });

  it('desligar espera o relatório; a que não desligou segue ligada com o motivo', async () => {
    await refreshNight();
    await turnOnNight(END);
    h.stopNight.mockImplementation(async (to: Server) => { if (to.id === 'c') throw refusal(500, 'ocupado'); return view({ closing: true }); });
    expect(await turnOffNight()).toBe(true);
    expect(useNight.getState()).toMatchObject({ awaitingReport: true, failures: [{ serverId: 'c', error: 'ocupado' }] });
    expect(machine('c')?.view?.on).toBe(true);
    expect(machine('a')?.view?.closing).toBe(true);
  });
});

describe('relatório', () => {
  it('a máquina que não respondeu diz por quê e as outras aparecem; a antiga não vira erro', async () => {
    h.getNightReports.mockImplementation(async (from: Server) => {
      if (from.id === 'b') throw refusal(500, 'disco cheio');
      if (from.id === 'c') throw refusal(404, 'Not Found');
      return [report('n-1')];
    });
    await loadNightReports();
    expect(useNight.getState()).toMatchObject({ reportsState: 'ready', reportFailures: [{ serverId: 'b', error: 'disco cheio' }] });
    expect(Object.keys(useNight.getState().reports)).toEqual(['a']);
  });

  it('autorizar vai só à máquina do item e o relatório volta atualizado', async () => {
    h.getNightReports.mockImplementation(async () => [report('n-1')]);
    await loadNightReports();
    const action: NightAction = { action: 'authorize', id: 'n-1', item: 'w1' };
    h.actOnNight.mockResolvedValue(report('n-1', { ended_at: END + 60 }));
    expect(await actNight('b', action)).toBe(true);
    expect(h.actOnNight.mock.calls.map(([to]) => (to as Server).id)).toEqual(['b']);
    expect(useNight.getState().reports.b[0].ended_at).toBe(END + 60);
    expect(useNight.getState().reports.a[0].ended_at).toBe(END);
    h.actOnNight.mockRejectedValue(refusal(409, 'a sessão não existe mais'));
    expect(await actNight('b', { ...action, item: 'w2' })).toBe(false);
    expect(useNight.getState().acts[nightActKey('b', 'n-1', 'w2')]).toEqual({ state: 'failed', error: 'a sessão não existe mais' });
  });

  it('autorizar um item não vale para o de mesmo número em outra noite', async () => {
    h.actOnNight.mockResolvedValue({ ok: true });
    await actNight('a', { action: 'authorize', id: 'n-1', item: 'w1' });
    expect(useNight.getState().acts[nightActKey('a', 'n-1', 'w1')]).toEqual({ state: 'done' });
    expect(useNight.getState().acts[nightActKey('a', 'n-2', 'w1')]).toBeUndefined();
    expect(await actNight('a', { action: 'authorize', id: 'n-2', item: 'w1' })).toBe(true);
    expect(h.actOnNight.mock.calls.map(([, action]) => (action as NightAction).id)).toEqual(['n-1', 'n-2']);
  });

  it('trocar com o modo ligado devolve só o aceite e não mexe nos relatórios', async () => {
    h.getNightReports.mockImplementation(async () => [report('n-1')]);
    await loadNightReports();
    h.actOnNight.mockResolvedValue({ ok: true });
    expect(await actNight('a', { action: 'change', id: 'n-1', item: 'c1', answer: 'outra' })).toBe(true);
    expect(useNight.getState().reports.a).toEqual([report('n-1')]);
  });

  it('máquina que saiu do app diz isso em vez de sumir com o toque', async () => {
    expect(await actNight('sumiu', { action: 'authorize', id: 'n-1', item: 'w1' })).toBe(false);
    expect(useNight.getState().acts[nightActKey('sumiu', 'n-1', 'w1')]).toEqual({ state: 'failed', error: m.chat_servidor_removido() });
  });

  it('visto vai a todas as máquinas da noite', async () => {
    h.actOnNight.mockResolvedValue(report('n-1', { seen: true }));
    await seeNight({ id: 'n-1', serverIds: ['a', 'c'] } as NightJoined);
    expect(h.actOnNight.mock.calls.map(([to, action]) => [(to as Server).id, action])).toEqual([
      ['a', { action: 'seen', id: 'n-1' }], ['c', { action: 'seen', id: 'n-1' }]]);
  });
});
