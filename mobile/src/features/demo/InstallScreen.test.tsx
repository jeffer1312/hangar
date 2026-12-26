// @vitest-environment happy-dom
import React, { act } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ push: vi.fn(), share: vi.fn(), error: vi.fn() }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: h.push }) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(), Share: { share: h.share } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: h.error } }));

import { InstallSteps } from './InstallScreen';
import { INSTALL_COMMAND, shareInstall } from './installLink';
import { mountElement, unmountAll } from '../../tests/dom';
import * as m from '@hangar/core/src/paraglide/messages';

const click = (el: HTMLElement, label: string) => act(async () => el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!.click());
beforeEach(() => { h.push.mockReset(); h.error.mockReset(); h.share.mockReset().mockResolvedValue({}); });
afterEach(unmountAll);

it('o comando segue o sistema escolhido e é ele que vai no compartilhamento', async () => {
  const el = await mountElement(<InstallSteps />);
  expect(el.textContent).toContain(INSTALL_COMMAND.windows);
  await click(el, m.install_os_unix());
  expect(el.textContent).toContain(INSTALL_COMMAND.unix);
  expect(el.textContent).not.toContain(INSTALL_COMMAND.windows);

  await click(el, m.install_send());
  const { message } = h.share.mock.calls[0][0];
  expect(message).toContain('https://hangar.dev.br');
  expect(message).toContain(INSTALL_COMMAND.unix);
  expect(message).not.toContain(INSTALL_COMMAND.windows);
});

it('sem sistema escolhido vão os dois comandos', async () => {
  await shareInstall();
  const { message } = h.share.mock.calls[0][0];
  for (const command of Object.values(INSTALL_COMMAND)) expect(message).toContain(command);
});

it('falha ao compartilhar aparece', async () => {
  h.share.mockRejectedValue(new Error('fixture-share-failed'));
  await shareInstall('windows');
  expect(h.error).toHaveBeenCalledExactlyOnceWith('fixture-share-failed');
});

it('criar conta e dúvida abrem as telas delas', async () => {
  const el = await mountElement(<InstallSteps />);
  await click(el, m.connect_create_free());
  await click(el, m.install_doubt());
  expect(h.push.mock.calls).toEqual([['/connect?mode=create'], ['/help']]);
});
