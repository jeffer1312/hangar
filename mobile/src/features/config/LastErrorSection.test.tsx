// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { beforeEach, expect, it, vi } from 'vitest';
import { LastErrorSection } from './LastErrorSection';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const state = vi.hoisted(() => ({ saved: undefined as string | undefined, copy: vi.fn(), share: vi.fn(), error: vi.fn(), ok: vi.fn() }));
vi.mock('../../stores/prefs', () => ({ prefs: { getString: () => state.saved, set: (_key: string, value: string) => { state.saved = value; } } }));
vi.mock('expo-clipboard', () => ({ setStringAsync: state.copy }));
vi.mock('react-native', async original => ({ ...await original<typeof import('react-native')>(), Share: { share: state.share } }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: state.error, ok: state.ok } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
const report = { timestamp: '2026-10-18T10:26:00Z', name: 'TypeError', message: 'Cannot read property of undefined',
  route: '/s/[server]/[name]/activity', stack: 'SubagentLive@main.jsbundle:1:99', componentStack: 'Activity@main.jsbundle:1:80',
  metadata: { platform: 'ios', runtime: 'native-2', updateId: 'ota-one' } };
beforeEach(() => { state.saved = undefined; vi.clearAllMocks(); state.copy.mockResolvedValue(undefined); state.share.mockResolvedValue({ action: 'sharedAction' }); });

async function mount() {
  const node = document.createElement('div');
  const root = createRoot(node);
  await act(async () => root.render(createElement(LastErrorSection)));
  return { node, close: () => act(async () => root.unmount()) };
}

it('mostra ausência de erro sem oferecer exportação vazia', async () => {
  const page = await mount();
  try {
    expect(page.node.textContent).toContain(m.native_last_error_empty());
    expect(page.node.querySelector('button')).toBeNull();
  } finally { await page.close(); }
});

it('reabre relatório salvo, mostra mensagem/rota/pilha e copia ou compartilha o mesmo conteúdo', async () => {
  state.saved = JSON.stringify({ report, pending: true });
  const page = await mount();
  try {
    for (const text of [report.message, report.route, report.stack, 'ota-one']) expect(page.node.textContent).toContain(text);
    await act(async () => page.node.querySelector<HTMLButtonElement>(`button[aria-label="${m.native_last_error_copy()}"]`)!.click());
    const copied = state.copy.mock.calls[0][0];
    expect(JSON.parse(copied)).toEqual(report);
    await act(async () => page.node.querySelector<HTMLButtonElement>(`button[aria-label="${m.native_last_error_export()}"]`)!.click());
    expect(state.share).toHaveBeenCalledWith({ message: copied });
  } finally { await page.close(); }
});

it('diz se o relatório já foi ao servidor ou ainda está só no aparelho', async () => {
  state.saved = JSON.stringify({ report, pending: true });
  let page = await mount();
  try { expect(page.node.textContent).toContain(m.native_last_error_not_sent()); } finally { await page.close(); }
  state.saved = JSON.stringify({ report, pending: false });
  page = await mount();
  try { expect(page.node.textContent).toContain(m.native_last_error_sent()); } finally { await page.close(); }
  state.saved = JSON.stringify({ report, pending: true });
  page = await mount();
  try {
    const { replayFatalError } = await import('../../net/fatalErrors');
    await act(async () => replayFatalError(async () => true));
    expect(page.node.textContent).toContain(m.native_last_error_sent());
  } finally { await page.close(); }
});

it('mostra a queda nativa que o iOS entrega com a tela aberta', async () => {
  const page = await mount();
  try {
    expect(page.node.textContent).toContain(m.native_last_error_empty());
    const { storeNativeCrash } = await import('../../net/fatalErrors');
    await act(async () => storeNativeCrash({ timestamp: '2026-12-13T10:00:00.000Z', signal: 11, exceptionType: 1, frames: ['Hangar+0x10'] },
      { platform: 'ios', version: '0.1.0', runtime: 'native-8' }));
    expect(page.node.textContent).toContain('SIGSEGV');
    expect(page.node.textContent).toContain('Hangar+0x10');
  } finally { await page.close(); }
});

it('mostra falha ao ler registro corrompido em vez de dizer que não houve erro', async () => {
  state.saved = '{invalid';
  const page = await mount();
  try {
    expect(page.node.textContent).toContain(m.native_last_error_read_failed());
    expect(page.node.textContent).not.toContain(m.native_last_error_empty());
  } finally { await page.close(); }
});

it('informa falha de cópia e exportação sem anunciar sucesso', async () => {
  state.saved = JSON.stringify({ report, pending: false });
  state.copy.mockRejectedValue(Error('clipboard-denied'));
  state.share.mockRejectedValue(Error('share-denied'));
  const page = await mount();
  try {
    for (const label of [m.native_last_error_copy(), m.native_last_error_export()]) {
      await act(async () => page.node.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!.click());
    }
    expect(state.error.mock.calls.map(call => call[0])).toEqual([m.native_last_error_copy_failed(), m.native_last_error_export_failed()]);
    expect(state.ok).not.toHaveBeenCalled();
  } finally { await page.close(); }
});

it('mostra a queda nativa legível e copia o relatório inteiro', async () => {
  const native = { ...report, kind: 'native', name: 'SIGABRT', message: 'EXC_CRASH · SIGABRT', route: '', stack: 'Hangar+0x1a2b', componentStack: '',
    native: { exceptionType: 10, exceptionCode: 0, signal: 6, terminationReason: 'Namespace SIGNAL, Code 6', exceptionClass: 'NSException',
      exceptionName: 'NSInvalidArgumentException', frames: ['libsystem_kernel.dylib+0x9f10', 'Hangar+0x1a2b'] } };
  state.saved = JSON.stringify({ report: native, pending: false });
  const page = await mount();
  try {
    const text = page.node.textContent;
    for (const line of [m.native_last_error_native_privacy(), m.native_last_error_native_exception({ value: 'EXC_CRASH (10) · 0' }),
      m.native_last_error_native_signal({ value: 'SIGABRT (6)' }), m.native_last_error_native_reason({ value: 'Namespace SIGNAL, Code 6' }),
      m.native_last_error_native_objc({ value: 'NSException · NSInvalidArgumentException' }), m.native_last_error_native_frames(),
      'libsystem_kernel.dylib+0x9f10', 'Hangar+0x1a2b']) expect(text).toContain(line);
    // A tela não despeja o JSON; copiar leva o relatório inteiro.
    expect(text).not.toContain('"exceptionType"');
    await act(async () => page.node.querySelector<HTMLButtonElement>(`button[aria-label="${m.native_last_error_copy()}"]`)!.click());
    expect(JSON.parse(state.copy.mock.calls[0][0])).toEqual(native);
  } finally { await page.close(); }
});
