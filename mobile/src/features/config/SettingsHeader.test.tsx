// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { SettingsHeaderTitle } from './SettingsHeader';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('../../stores/servers', () => ({}));
vi.mock('../../stores/sessions', () => ({}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

it('o título abre a troca de máquina só quando há outra disponível', async () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  const open = vi.fn();
  const server = { id: 'dev', label: 'notebook', offline: false, color: 'green', connectionLabel: 'notebook, conectado' };
  const render = (canSwitch: boolean) => root.render(
    <SettingsHeaderTitle title={m.config_modal_titulo()} server={{ ...server, canSwitch }} onOpenServer={open} />,
  );
  try {
    await act(async () => render(true));
    const control = host.querySelector('button')!;
    expect(host.querySelector('[role="header"]')?.textContent).toBe(m.config_modal_titulo());
    expect(control.getAttribute('aria-label')).toBe(server.connectionLabel);
    expect(control.textContent).toBe(server.label);
    await act(async () => control.click());
    expect(open).toHaveBeenCalledTimes(1);
    await act(async () => render(false));
    expect(host.querySelector('button')).toBeNull();
    expect(host.textContent).toContain(server.label);
  } finally {
    await act(async () => root.unmount());
  }
});
