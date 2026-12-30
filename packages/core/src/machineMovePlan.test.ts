// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { readMachineMovePreview } from './machineMove';
import {
  MACHINE_MOVE_WAITING, machineMoveChips, machineMoveCompanions, machineMoveExcess, machineMoveFolderStays, machineMoveHeadline, machineMoveLighter, machineMoveLoad, machineMoveLost,
  machineMoveOverRoom, machineMoveRefused,
  machineMoveStartsPicked, machineMoveStep, machineMoveWeight, type MachineMoveRider, type MachineMoveStep,
} from './machineMovePlan';
import type { SessionInfo } from './types';

const MB = 1024 * 1024;
const row = (name: string, extra: Partial<SessionInfo> = {}) => ({ name, provider: 'claude', state: 'idle', ...extra }) as SessionInfo;
const rider = (name: string, raw: Record<string, unknown>): MachineMoveRider => ({ name, preview: readMachineMovePreview({ ok: true, ...raw }, 'casa') });

const shared = {
  folder: '/r/a', deletes: true, files_room: 10 * MB, bytes: 1000, conversation: { mode: 'native', bytes: 5000 },
  ignored: [{ path: 'planos/', bytes: 2000 }, { path: '.env', bytes: 10, keep: true, hint: 'secret' }, { path: 'node_modules/', bytes: 400 * MB, hint: 'rebuilt' }, { path: 'videos/', bytes: 900 * MB }],
};

describe('quem vai e o que vai', () => {
  it('o grupo traz as outras desta máquina que ainda podem ir', () => {
    const me = row('a', { pair_gid: 'g' });
    const going = { state: 'running', provider: 'claude', account: '', machine: 'casa', move_phase: 'sent' } as const;
    const rows = [me, row('b', { pair_gid: 'g' }), row('c', { pair_gid: 'outro' }), row('orq', { pair_gid: 'g', provider: 'orq' }), row('d', { pair_gid: 'g', handoff: going }),
      row('e', { pair_gid: 'g', handoff: { ...going, state: 'failed', move_phase: 'failed' } })];
    expect(machineMoveCompanions(me, rows).map((r) => r.name)).toEqual(['b', 'e']);
    expect(machineMoveCompanions(row('x'), rows)).toEqual([]);
  });

  it('cada pasta mostra os arquivos uma vez, e só o que não se acusa de nada vem marcado', () => {
    const riders = [rider('a', shared), rider('b', shared), rider('c', { ...shared, folder: '/r/c', ignored: [{ path: 'planos/', bytes: 1 }] })];
    const chips = machineMoveChips(riders);
    expect(chips.map((c) => [c.session, c.path])).toEqual([['a', 'planos/'], ['a', '.env'], ['a', 'node_modules/'], ['a', 'videos/'], ['c', 'planos/']]);
    const picked = chips.filter(machineMoveStartsPicked);
    const keys = new Set(picked.map((c) => c.key));
    expect(machineMoveLoad(riders, chips, keys)).toEqual({ files: ['planos/'], leave: [], also: [{ name: 'b', files: ['planos/'], leave: [] }, { name: 'c', files: ['planos/'], leave: [] }] });
    expect(machineMoveLost(chips, keys)).toEqual(['.env', 'videos/']);
    expect(machineMoveWeight(riders, picked)).toEqual({ sessions: [6000, 6000, 6000], files: 2001, total: 20001 });
    expect([machineMoveOverRoom(riders, picked), machineMoveOverRoom(riders, chips)]).toEqual([false, true]);
  });

  it('o arquivo novo desmarcado fica aqui, segura a pasta e abre espaço para a conversa inteira', () => {
    const raw = { ok: false, refusal: { code: 'machine_move_package_too_big' }, over: 50 * MB, folder: '/r/a', deletes: true, files_room: 0, bytes: 90 * MB,
      conversation: { mode: 'summary', reason: 'too_big', bytes: 20, over: 70 * MB }, ignored: [{ path: 'dados.csv', bytes: 10 }],
      fresh: [{ path: 'videos/', bytes: 80 * MB }, { path: 'nota.txt', bytes: 5 }] };
    const riders = [rider('a', raw), rider('b', raw)];
    const chips = machineMoveChips(riders);
    expect(chips.map((c) => c.path)).toEqual(['videos/', 'dados.csv', 'nota.txt']);
    const all = new Set(chips.filter(machineMoveStartsPicked).map((c) => c.key));
    expect([all.size, machineMoveExcess(machineMoveLighter(riders, chips, all)), machineMoveFolderStays(chips, all)]).toEqual([3, 50 * MB, false]);
    const some = new Set([...all].filter((key) => !key.endsWith('videos/')));
    const lighter = machineMoveLighter(riders, chips, some);
    expect([machineMoveExcess(lighter), machineMoveFolderStays(chips, some), machineMoveLost(chips, new Set())]).toEqual([0, true, []]);
    expect(lighter[0].preview).toMatchObject({ bytes: 10 * MB, files_room: 30 * MB - 20, conversation: { mode: 'native', reason: null } });
    expect(machineMoveLoad(riders, chips, some)).toEqual({ files: ['dados.csv'], leave: ['videos/'], also: [{ name: 'b', files: ['dados.csv'], leave: ['videos/'] }] });
  });

  it('desmarcar abre o espaço que o arquivo ocupa no pacote, não o do disco', () => {
    const raw = { ok: false, refusal: { code: 'machine_move_package_too_big' }, over: 500, bytes: 900, fresh: [{ path: 'tabela.csv', bytes: 1000, packed: 100 }, { path: 'filme.mp4', bytes: 800, packed: 790 }] };
    const riders = [rider('a', raw)];
    const chips = machineMoveChips(riders);
    const without = (path: string) => machineMoveExcess(machineMoveLighter(riders, chips, new Set(chips.filter((c) => c.path !== path).map((c) => c.key))));
    expect([without('tabela.csv'), without('filme.mp4')]).toEqual([400, 0]);
  });

  it('o que não dá para copiar aparece sem poder marcar, e o que já ficou aqui começa desmarcado', () => {
    const chips = machineMoveChips([rider('a', { files_room: 10, ignored: [{ path: 'pgdata/', bytes: 0, blocked: true }], fresh: [{ path: 'videos/', bytes: 5, hint: 'stays' }, { path: 'a.txt', bytes: 5 }] })]);
    const of = (path: string) => { const chip = chips.find((c) => c.path === path)!; return [chip.shown, chip.sendable, machineMoveStartsPicked(chip)]; };
    expect([of('pgdata/'), of('videos/'), of('a.txt')]).toEqual([[true, false, false], [true, true, false], [true, true, true]]);
  });
});

describe('o andamento de cada sessão', () => {
  const moving = (phase: string, extra: Record<string, unknown> = {}, state = 'idle') =>
    row('a', { state: state as SessionInfo['state'], handoff: { state: 'running', provider: 'claude', account: '', machine: 'casa', move_id: 'm1', move_phase: phase as 'sent', ...extra } });
  const run = (steps: [SessionInfo | undefined, boolean][]) => steps.reduce((prev, [here, there]) => machineMoveStep(prev, here, there, 'm1'), MACHINE_MOVE_WAITING);

  it('segue as fases da linha e termina quando ela sai daqui', () => {
    expect(run([[row('a'), false]]).kind).toBe('queued');
    expect(run([[moving('waiting_idle', {}, 'working'), false]]).kind).toBe('turn');
    const half = run([[moving('sent', { package_bytes: 100, sent_bytes: 50 }), false]]);
    expect(half).toMatchObject({ kind: 'sending', bytes: 50 });
    expect(half.part).toBeGreaterThan(run([[moving('sent', { package_bytes: 100 }), false]]).part);
    expect(run([[moving('opening'), false], [undefined, true]]).kind).toBe('done');
    expect(run([[moving('sent'), false], [undefined, false]]).kind).toBe('sending');
  });

  it('cancelada, desfeita e recusada ficam aqui, e a mudança de antes não conta', () => {
    expect(run([[moving('waiting_idle'), false], [row('a'), false]]).kind).toBe('stopped');
    expect(run([[moving('failed', { code: 'machine_move_no_space' }), false]])).toMatchObject({ kind: 'failed', reason: expect.any(String) });
    expect(run([[moving('failed', { move_id: 'm0' }), false]]).kind).toBe('queued');
    expect(machineMoveRefused({ code: 'x', detail: 'motivo' }).reason).toBe('motivo');
  });

  it('o fim diz se foram todas, algumas ou nenhuma', () => {
    const done: MachineMoveStep = { ...MACHINE_MOVE_WAITING, kind: 'done' };
    const failed = machineMoveRefused(null);
    const end = (steps: MachineMoveStep[]) => machineMoveHeadline(steps, 'Casa').end;
    expect([end([done, MACHINE_MOVE_WAITING]), end([done, done]), end([done, failed]), end([failed])]).toEqual([null, 'all', 'some', 'none']);
  });
});
