import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Server } from '@hangar/core';

const { put } = vi.hoisted(() => ({ put: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), putHideChildren: put }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }),
}));

import { useAparencia } from '../../stores/aparencia';
import { useServers } from '../../stores/servers';
import { _resetHideChildrenForTests, chooseHideChildren, receiveHideChildren } from './hideChildren';

const pc = { id: 'pc' } as Server;
const vps = { id: 'vps' } as Server;
const hidden = () => useAparencia.getState().hideChildSessions;
const chosen = (enabled: boolean, stamp: number) => ({ enabled, stamp });
const empty = { enabled: false, stamp: 0 };
const failure = (status: number) => Object.assign(new Error(`http ${status}`), { status });

beforeEach(() => {
  _resetHideChildrenForTests();
  useAparencia.getState().setHideChildSessions(false);
  useServers.setState({ servers: [pc, vps] });
  vi.spyOn(Date, 'now').mockReturnValue(250);
  put.mockReset();
});
afterEach(() => { vi.restoreAllMocks(); });

it('follows the newest choice, whatever machine sends it', () => {
  receiveHideChildren(pc, chosen(true, 200));
  expect(hidden()).toBe(true);
  receiveHideChildren(vps, chosen(false, 100));
  expect(hidden()).toBe(true);
  receiveHideChildren(vps, chosen(false, 300));
  expect(hidden()).toBe(false);
});

it('offers what this device already had only while nobody chose', () => {
  put.mockResolvedValue(chosen(true, 1));
  receiveHideChildren(pc, empty);
  expect(put).not.toHaveBeenCalled();
  useAparencia.getState().setHideChildSessions(true);
  receiveHideChildren(pc, empty);
  expect(put.mock.calls).toEqual([[pc, true, { ifAbsent: true }]]);
});

it('tries the next machine, and gives the switch back when all of them refuse', async () => {
  receiveHideChildren(vps, chosen(false, 200));
  receiveHideChildren(pc, chosen(false, 200));
  put.mockRejectedValueOnce(failure(503)).mockResolvedValueOnce(chosen(true, 201));
  await chooseHideChildren(true, 'pc');
  expect(put.mock.calls.map(([server]) => server)).toEqual([pc, vps]);
  expect(hidden()).toBe(true);
  put.mockRejectedValueOnce(failure(503)).mockRejectedValueOnce(failure(500));
  await expect(chooseHideChildren(false, 'pc')).rejects.toThrow('http 500');
  expect(hidden()).toBe(true);
});

it('sends one change at a time and ends on the last one', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  let answer!: (choice: ReturnType<typeof chosen>) => void;
  put.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  put.mockResolvedValueOnce(chosen(false, 301));
  const first = chooseHideChildren(true, 'pc');
  const last = chooseHideChildren(false, 'pc');
  expect(put).toHaveBeenCalledTimes(1);
  answer(chosen(true, 300));
  await Promise.all([first, last]);
  expect(put.mock.calls[1]).toEqual([pc, false, { known: 300 }]);
  expect(hidden()).toBe(false);
});

it('keeps the change here while no machine has the route, and sends it to the first that does', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  put.mockRejectedValueOnce(failure(404));
  await chooseHideChildren(true, 'pc');
  expect(hidden()).toBe(true);
  put.mockResolvedValueOnce(chosen(true, 251));
  receiveHideChildren(vps, chosen(false, 210));
  await vi.waitFor(() => expect(put).toHaveBeenLastCalledWith(vps, true, { known: 210 }));
  expect(hidden()).toBe(true);
});

it('drops a waiting change when another device chose after it', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  put.mockRejectedValueOnce(failure(404));
  await chooseHideChildren(true, 'pc');
  receiveHideChildren(vps, chosen(false, 300));
  expect(put).toHaveBeenCalledTimes(1);
  expect(hidden()).toBe(false);
});

it('never retries over what another device chose meanwhile', async () => {
  receiveHideChildren(vps, chosen(false, 200));
  receiveHideChildren(pc, chosen(false, 200));
  let fail!: (err: Error) => void;
  put.mockImplementationOnce(() => new Promise((_, reject) => { fail = reject; }));
  const change = chooseHideChildren(true, 'pc');
  receiveHideChildren(vps, chosen(false, 300));
  fail(failure(503));
  await change;
  expect(put).toHaveBeenCalledTimes(1);
  expect(hidden()).toBe(false);
});

it('leaves out a machine removed from the app', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  useServers.setState({ servers: [vps] });
  await chooseHideChildren(true);
  expect(put).not.toHaveBeenCalled();
  expect(hidden()).toBe(true);
});
