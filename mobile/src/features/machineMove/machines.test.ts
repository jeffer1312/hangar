import { afterEach, expect, test, vi } from 'vitest';
import { Alert } from 'react-native';

const back = vi.hoisted(() => vi.fn());
const servers = vi.hoisted(() => [{ id: 'pc', label: 'PC', baseUrl: 'http://pc.test:8765', token: 't1' }]);
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers }) } }));
vi.mock('../../stores/sessions', () => ({ useSessions: { getState: () => ({ tags: {} }) } }));
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), machineMoveBack: back }));

import * as m from '@hangar/core/src/paraglide/messages';
import { cancelMove, moveBackHere } from './machines';

const refusal = (status: number | undefined, params?: Record<string, unknown>) =>
  Object.assign(new Error('recusou'), { status, code: 'machine_move_peer_unreachable', envelope: params ? { params } : undefined });

afterEach(() => { vi.restoreAllMocks(); back.mockReset(); });

test('voltar mesmo assim só aparece quando a recusa traz params.force', async () => {
  const alert = vi.spyOn(Alert, 'alert');
  back.mockRejectedValueOnce(refusal(409, { force: true }));
  await moveBackHere('pc', 'mv1', 'Notebook');
  const buttons = alert.mock.calls[0]?.[2] as { onPress?: () => void }[];
  expect(buttons).toHaveLength(2);
  back.mockResolvedValueOnce(undefined);
  buttons[1]!.onPress!();
  expect(back).toHaveBeenLastCalledWith(servers[0], 'mv1', true);

  alert.mockClear();
  for (const error of [refusal(503), refusal(undefined), refusal(409, { force: false })]) {
    back.mockRejectedValueOnce(error);
    await moveBackHere('pc', 'mv1', 'Notebook');
  }
  expect(alert).toHaveBeenCalledTimes(3);
  expect(alert.mock.calls.every((call) => call[2] === undefined)).toBe(true);
});

test('máquina que saiu do app avisa em vez de não fazer nada', async () => {
  const alert = vi.spyOn(Alert, 'alert');
  await moveBackHere('sumiu', 'mv1', 'Notebook');
  await cancelMove('sumiu', 'api');
  expect(alert.mock.calls.map((call) => call[1])).toEqual([m.chat_servidor_removido(), m.chat_servidor_removido()]);
  expect(back).not.toHaveBeenCalled();
});
