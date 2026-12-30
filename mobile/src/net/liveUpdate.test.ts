import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const updates = vi.hoisted(() => ({ isEnabled: true, checkForUpdateAsync: vi.fn(), fetchUpdateAsync: vi.fn(), reloadAsync: vi.fn() }));
const recorded = vi.hoisted(() => [] as { evento: string }[]);
vi.mock('expo-updates', () => updates);
vi.mock('@hangar/core', () => ({ registrarDiag: (event: { evento: string }) => { recorded.push(event); } }));

const T0 = 10_000_000;
let mod: typeof import('./liveUpdate');
const back = async (awayMs: number, idle: () => boolean, now = T0) => {
  const done = mod.updateOnReturn(awayMs, idle, now);
  await vi.runAllTimersAsync();
  await done;
};

beforeEach(async () => {
  vi.useFakeTimers();
  vi.resetModules();
  recorded.length = 0;
  updates.checkForUpdateAsync.mockReset().mockResolvedValue({ isAvailable: true });
  updates.fetchUpdateAsync.mockReset().mockResolvedValue({ isNew: true });
  updates.reloadAsync.mockReset().mockResolvedValue(undefined);
  mod = await import('./liveUpdate');
});
afterEach(() => { vi.useRealTimers(); });

it('baixa numa volta e reinicia na volta seguinte, depois de um tempo fora e só na lista', async () => {
  await back(mod.APPLY_AFTER_MS, () => true);
  expect(updates.fetchUpdateAsync).toHaveBeenCalledTimes(1);
  expect(updates.reloadAsync).not.toHaveBeenCalled();
  await back(mod.APPLY_AFTER_MS - 1, () => true);
  await back(mod.APPLY_AFTER_MS, () => false);
  expect(updates.reloadAsync).not.toHaveBeenCalled();
  await back(mod.APPLY_AFTER_MS, () => true);
  expect(updates.reloadAsync).toHaveBeenCalledTimes(1);
});

it('aviso tocado que abre a conversa logo depois da volta não perde o destino', async () => {
  await back(0, () => true);
  let onList = true;
  setTimeout(() => { onList = false; }, 100);
  await back(mod.APPLY_AFTER_MS, () => onList);
  expect(updates.reloadAsync).not.toHaveBeenCalled();
});

it('sem novidade, não procura de novo a cada volta; falha fica registrada e a próxima tentativa funciona', async () => {
  updates.checkForUpdateAsync.mockRejectedValueOnce(new Error('offline'));
  await back(0, () => true);
  expect(recorded.map((event) => event.evento)).toEqual(['app.update_failed']);
  await back(0, () => true, T0 + mod.CHECK_EVERY_MS - 1);
  expect(updates.checkForUpdateAsync).toHaveBeenCalledTimes(1);
  await back(0, () => true, T0 + mod.CHECK_EVERY_MS);
  expect(updates.fetchUpdateAsync).toHaveBeenCalledTimes(1);
});
