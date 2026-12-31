import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { PEER_STALE_MS, healthOf, peerIds, railMachines, type Server, type StatusMachine, type StatusSnapshot } from '@hangar/core';
import { mergedHealth, railItems, remoteBad, serverRailItems } from './machines';

const NOW = 1_000_000_000;
const machine = (id: string, extra: Partial<StatusMachine> = {}): StatusMachine =>
  ({ id, label: id.toUpperCase(), this_machine: false, state: 'ok', outdated: false, lan: false, ...extra });
const bad = (code = 'session_dead') => ({ severity: 'bad' as const, code, target: 'sessions' as const, args: [] });
const snap = (extra: Partial<StatusSnapshot> = {}): StatusSnapshot => ({ generated_at: 'x', attention: [], ...extra });
const host = { mem_total: 100, mem_available: 50, swap_total: 0, swap_used: 0, cpus: 4, cpu_pct: 20,
  disk_home: { used: 0, total: 1 }, dir_hangar: { computing: false }, dir_build_cache: { computing: false } };

const local = snap({
  attention: [bad()],
  machines: [machine('pc', { this_machine: true }), machine('app:phone'), machine('note'), machine('vps', { state: 'down' })],
});

describe('trilho de máquinas', () => {
  it('uma máquina só (aparelhos não contam): sem trilho', () => {
    expect(railMachines(snap({ machines: [machine('pc', { this_machine: true }), machine('app:phone')] }))).toBeNull();
    expect(railItems(snap({ machines: [machine('pc', { this_machine: true })] }), {}, NOW)).toBeNull();
  });

  it('pula "app:" e lê só as outras de pé', () => {
    expect(railMachines(local)!.map((mc) => mc.id)).toEqual(['pc', 'note', 'vps']);
    expect(peerIds(local.machines)).toEqual(['note']);
  });

  it('itens: a daqui pelo retrato local, a outra pelo dela, a fora apagada', () => {
    const items = railItems(local, { note: { snap: snap({ host, attention: [bad(), bad('exits_crash')] }), at: NOW - 1000 } }, NOW)!;
    expect(items.map((it) => [it.id, it.local, it.bad, it.unreachable])).toEqual([['pc', true, 1, false], ['note', false, 1, false], ['vps', false, 0, true]]);
    expect(items[1].bands).not.toBeNull();
    expect(items[2].bands).toBeNull();
    // A fora nunca mostra retrato guardado.
    expect(railItems(local, { vps: { snap: snap({ host, attention: [bad()] }), at: NOW } }, NOW)![2]).toMatchObject({ unreachable: true, snap: undefined, bad: 0 });
  });

  it('o número do ícone soma as outras máquinas com retrato válido', () => {
    const items = railItems(local, { note: { snap: snap({ attention: [bad(), bad()] }), at: NOW } }, NOW);
    expect(remoteBad(items)).toBe(2);
    expect(remoteBad(null)).toBe(0);
  });

  it('retrato de outra máquina vence em 90 s: sai dos anéis e do número', () => {
    const old = { snap: snap({ host, attention: [bad()] }), at: NOW - PEER_STALE_MS - 1 };
    const items = railItems(local, { note: old }, NOW)!;
    expect(items[1]).toMatchObject({ bad: 0, bands: null, unreachable: false, failed: false });
    expect(remoteBad(items)).toBe(0);
    // Vencido e com a leitura automática falhando: neutro, não "fora do ar" (só a lista local diz que caiu).
    expect(railItems(local, { note: { ...old, failure: { detail: '502' } } }, NOW)![1]).toMatchObject({ unreachable: false, failed: true });
  });

  it('falha com retrato ainda válido segue mostrando o retrato', () => {
    const items = railItems(local, { note: { snap: snap({ attention: [bad()] }), at: NOW - 1000, failure: { detail: '502' } } }, NOW)!;
    expect(items[1]).toMatchObject({ bad: 1, unreachable: false, failed: false });
  });

  it('ícone: soma, brilho vermelho e onde estão os problemas', () => {
    const items = railItems(local, { note: { snap: snap({ attention: [bad(), bad()] }), at: NOW } }, NOW);
    const health = healthOf(local);
    expect(mergedHealth(health, items, false)).toEqual({ badge: '3', glow: 'bad',
      where: `${m.mobile_status_bad_at_one({ name: 'PC' })}, ${m.mobile_status_bad_at({ count: '2', name: 'NOTE' })}` });
    // Sem problema fora daqui: o de sempre, sem dizer onde.
    expect(mergedHealth(healthOf(snap()), railItems(local, {}, NOW), false)).toEqual({ badge: null, glow: 'ok', where: '' });
    expect(mergedHealth(health, items, true).badge).toBe('!');
  });

  it('linha que não mudou mantém o mesmo objeto; a que mudou vem nova', () => {
    const peers = { note: { snap: snap({ host, attention: [bad()] }), at: NOW } };
    const first = railItems(local, peers, NOW)!;
    const next = railItems({ ...local }, peers, NOW, first)!;
    expect(next[1]).toBe(first[1]);
    expect(next[2]).toBe(first[2]);
    // A daqui ganhou retrato novo: linha nova.
    expect(next[0]).not.toBe(first[0]);
    expect(railItems(local, { note: { snap: snap({ host }), at: NOW } }, NOW, first)![1]).not.toBe(first[1]);
  });

  it('trilho por servidores do app mostra todos os PCs próprios mesmo sem peers no servidor ativo', () => {
    const s1: Server = { id: 's1', label: 'Casa', baseUrl: 'https://casa.test', token: 't1' };
    const s2: Server = { id: 's2', label: 'Notebook', baseUrl: 'https://note.test', token: 't2' };
    const s3: Server = { id: 's3', label: 'VPS', baseUrl: 'https://vps.test', token: 't3' };
    const onlyLocal = snap({ host, attention: [bad()], machines: [machine('casa', { this_machine: true })] });
    expect(serverRailItems([s1], 's1', 's1', { kind: 'ok', label: 'Casa', snap: onlyLocal }, {}, new Set(), NOW)).toBeNull();
    const items = serverRailItems(
      [s1, s2, s3],
      's1',
      's1',
      { kind: 'down', label: 'Casa' },
      { s2: { snap: snap({ host, attention: [bad(), bad()] }), at: NOW - 1000 } },
      new Set(['s3']),
      NOW,
    )!;
    expect(items.map((it) => [it.id, it.label, it.local, it.serverId, it.bad, it.unreachable])).toEqual([
      ['s1', 'Casa', true, 's1', 0, true],
      ['s2', 'Notebook', false, 's2', 2, false],
      ['s3', 'VPS', false, 's3', 0, true],
    ]);
  });
});
