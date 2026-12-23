import { beforeEach, expect, it, vi } from 'vitest';
import type { Server } from '@hangar/core';

const { put } = vi.hoisted(() => ({ put: vi.fn() }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), putHideChildren: put }));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }),
}));

import { useAparencia } from '../../stores/aparencia';
import { _resetHideChildrenForTests, chooseHideChildren, receiveHideChildren } from './hideChildren';

const pc = { id: 'pc' } as Server;
const vps = { id: 'vps' } as Server;
const hidden = () => useAparencia.getState().hideChildSessions;
const chosen = (enabled: boolean, stamp: number) => ({ configured: true, enabled, stamp });
const empty = { configured: false, enabled: false, stamp: 0 };
const failure = (status: number) => Object.assign(new Error(`http ${status}`), { status });

beforeEach(() => {
  _resetHideChildrenForTests();
  useAparencia.getState().setHideChildSessions(false);
  put.mockReset();
});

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

it('gives the switch back when the machine refuses', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  put.mockRejectedValueOnce(failure(500));
  await expect(chooseHideChildren(true, 'pc')).rejects.toThrow('http 500');
  expect(hidden()).toBe(false);
});

it('sends one change at a time and ends on the last one', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  let answer!: (choice: ReturnType<typeof chosen>) => void;
  put.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  put.mockResolvedValueOnce(chosen(false, 202));
  const first = chooseHideChildren(true, 'pc');
  const last = chooseHideChildren(false, 'pc');
  expect(put).toHaveBeenCalledTimes(1);
  answer(chosen(true, 201));
  await Promise.all([first, last]);
  expect(put.mock.calls[1]).toEqual([pc, false, { known: 201 }]);
  expect(hidden()).toBe(false);
});

it('keeps the change here while no machine has the route, and sends it to the first that does', async () => {
  receiveHideChildren(pc, chosen(false, 200));
  put.mockRejectedValueOnce(failure(404));
  await chooseHideChildren(true, 'pc');
  expect(hidden()).toBe(true);
  put.mockResolvedValueOnce(chosen(true, 301));
  receiveHideChildren(vps, chosen(false, 300));
  await vi.waitFor(() => expect(put).toHaveBeenLastCalledWith(vps, true, { known: 300 }));
  expect(hidden()).toBe(true);
});
