import { beforeEach, expect, test, vi } from 'vitest';

const recorded = vi.hoisted(() => [] as Record<string, unknown>[]);
const native = vi.hoisted(() => ({ read: vi.fn() }));
vi.mock('@hangar/core', () => ({ registrarDiag: (event: Record<string, unknown>) => { recorded.push(event); }, errorClass: () => undefined }));
vi.mock('../../modules/app-memory', () => ({ default: native }));

import { countClosedChat, memoryFields, recordMemory } from './appMemory';

beforeEach(() => { recorded.length = 0; });

test('Android reports the app memory and the free share of the device', async () => {
  native.read.mockResolvedValue({ used: 1900, swap: 1300, native: 320, java: 60, deviceFree: 2300, total: 11500 });
  countClosedChat();
  expect(await memoryFields()).toMatchObject({ app_mem: 1900, mem_free: 20, chats_closed: 1 });
});

test('iPhone leaves the device share out: the system only tells what the app may still use', async () => {
  native.read.mockResolvedValue({ used: 410, appLeft: 2900, total: 7600 });
  const fields = await memoryFields();
  expect(fields.app_mem).toBe(410);
  expect(fields.mem_free).toBeUndefined();
});

test('a failed reading is reported once and never as a memory line', async () => {
  native.read.mockRejectedValue(new Error('task_info 5'));
  await recordMemory('visible');
  await recordMemory('visible');
  expect(recorded.map((event) => event.evento)).toEqual(['app.memory_failed']);
});
