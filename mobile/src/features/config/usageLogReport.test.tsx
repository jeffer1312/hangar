// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DiagReportAllResult, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ summary: vi.fn(), send: vi.fn(), resend: vi.fn() }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getDiagSummaryForServer: calls.summary,
  sendDiagReportAll: calls.send,
  resendDiagReportMissed: calls.resend,
}));
vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { active: () => Server; servers: Server[] }) => unknown) => selector({ active: () => a, servers: [a] }),
}));
vi.mock('expo-file-system', () => ({ Directory: { pickDirectoryAsync: vi.fn() } }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('expo-updates', () => ({ runtimeVersion: 'test' }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('./Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('./SectionCard', () => ({ SectionCard: ({ children }: { children: ReactNode }) => createElement('article', null, children) }));
vi.mock('./SettingsRow', () => ({
  SettingsRow: ({ title, description, children, right }: { title: string; description?: string; children?: ReactNode; right?: ReactNode }) =>
    createElement('section', null, title, description, right, children),
}));
vi.mock('./ServerConfigParts', () => ({ useInputStyle: () => ({ style: {} }) }));
vi.mock('./PageHeader', () => ({
  Pill: ({ label, onPress, disabled }: { label: string; onPress: () => void; disabled?: boolean }) => createElement('button', { onClick: onPress, disabled }, label),
  PageHeader: () => null,
}));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));

import UsageLogPage from '../../../app/config/usage-log';
import { resetKept } from './keptState';

const roots = new Set<Root>();
async function mount() {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(UsageLogPage)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
const button = (c: HTMLElement, label: string) => [...c.querySelectorAll('button')].find((b) => b.textContent === label);
const textarea = (c: HTMLElement) => c.querySelector<HTMLTextAreaElement>(`[aria-label="${m.native_settings_diary_report_text_label()}"]`)!;

beforeEach(() => {
  vi.resetAllMocks();
  calls.summary.mockResolvedValue({ dias: 1, bytes: 10, arquivos: [], dias_guardados: 7, ultimas: [] });
});
afterEach(unmountAll);

describe('Diário: relatório ao sair e voltar', () => {
  it('o envio segue com a tela fechada e o código aparece ao voltar', async () => {
    let finish: (r: DiagReportAllResult) => void = () => {};
    calls.send.mockReturnValue(new Promise<DiagReportAllResult>((resolve) => { finish = resolve; }));
    const first = await mount();
    await act(async () => {
      const t = textarea(first);
      t.value = 'travou ao abrir';
      t.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => button(first, m.native_settings_diary_report_send())!.click());
    expect(calls.send).toHaveBeenCalledTimes(1);
    await unmountAll();

    await act(async () => finish({ code: 'abcd1234', results: [{ server: a, result: { ok: true, code: 'abcd1234' } }] } as unknown as DiagReportAllResult));
    const back = await mount();
    expect(back.textContent).toContain(m.native_settings_diary_report_sent());
    expect(back.textContent).toContain('abcd1234');
  });

  it('novo relatório: o código fica à vista até o próximo envio, que sai do zero', async () => {
    resetKept();
    calls.send.mockResolvedValueOnce({ code: 'c1', results: [{ server: a, result: { ok: true, code: 'c1' } }] } as unknown as DiagReportAllResult);
    const page = await mount();
    await act(async () => button(page, m.native_settings_diary_report_send())!.click());
    expect(page.textContent).toContain('c1');
    expect(button(page, m.native_settings_diary_report_send())).toBeUndefined();
    await act(async () => button(page, m.native_settings_diary_report_new())!.click());
    expect(page.textContent).toContain('c1');
    calls.send.mockResolvedValueOnce({ code: 'c2', results: [{ server: a, result: { ok: true, code: 'c2' } }] } as unknown as DiagReportAllResult);
    await act(async () => button(page, m.native_settings_diary_report_send())!.click());
    expect(calls.send).toHaveBeenCalledTimes(2);
    expect(calls.resend).not.toHaveBeenCalled();
    expect(page.textContent).toContain('c2');
    expect(page.textContent).not.toContain('c1');
  });

  it('o texto digitado volta com a tela', async () => {
    const first = await mount();
    await act(async () => {
      const t = textarea(first);
      t.value = 'rascunho do problema';
      t.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await unmountAll();
    expect(textarea(await mount()).value).toBe('rascunho do problema');
  });

  it('envio recusado sem código não trava o próximo: oferece novo relatório', async () => {
    resetKept();
    calls.send.mockResolvedValueOnce({ code: null, group: null, results: [{ server: a, result: { ok: false, code: '404', kind: 'unsupported' } }] } as unknown as DiagReportAllResult);
    const page = await mount();
    await act(async () => button(page, m.native_settings_diary_report_send())!.click());
    expect(page.textContent).toContain(m.native_settings_diary_report_unsupported());
    await act(async () => button(page, m.native_settings_diary_report_new())!.click());
    expect(button(page, m.native_settings_diary_report_send())?.disabled).toBe(false);
  });
});
