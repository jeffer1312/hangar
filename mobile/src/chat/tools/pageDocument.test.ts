// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const clip = vi.hoisted(() => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('expo-clipboard', () => clip);
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../stores/servers', () => ({ useServers: () => null }));
import { usePageWebView } from './pageDocument';

it('a página copia só logo depois de um toque do leitor, uma vez por toque', async () => {
  let hook!: ReturnType<typeof usePageWebView>;
  function Probe() { hook = usePageWebView({ theme: 'dark', styles: { variables: {} } }, true); return null; }
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Probe)));
  try {
    hook.copy('sem toque');
    expect(clip.setStringAsync).not.toHaveBeenCalled();
    hook.touched();
    hook.copy('com toque');
    hook.copy('de novo');
    expect(clip.setStringAsync).toHaveBeenCalledTimes(1);
    expect(clip.setStringAsync).toHaveBeenCalledWith('com toque');
  } finally {
    await act(async () => root.unmount());
  }
});
