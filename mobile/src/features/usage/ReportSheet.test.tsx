// @vitest-environment happy-dom
import React, { act, useState, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
type SheetProps = { open: boolean; onDismiss: () => void; onPresentError: () => void; children: ReactNode };
const native = vi.hoisted(() => ({ props: null as unknown, mounted: false }));
vi.mock('../../ui/Sheet', () => ({ Sheet: (props: SheetProps) => {
  native.props = props;
  React.useEffect(() => { native.mounted = true; return () => { native.mounted = false; }; }, []);
  return React.createElement('aside', null, props.children);
} }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => React.createElement('i', { 'data-icon': name }) }));
vi.mock('../../ui/ProviderGlyph', () => ({ ProviderGlyph: () => null }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), light: vi.fn() } }));
vi.mock('expo-router', () => ({ useRouter: () => ({ canGoBack: () => true }), useIsFocused: () => true, Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 72 }));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('expo-secure-store', () => ({ getItemAsync: vi.fn(async () => null), setItemAsync: vi.fn(async () => {}), deleteItemAsync: vi.fn(async () => {}) }));
import { Picker, ReportSheet } from './CostsVisuals';
import { Choice } from './ReportUI';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
let root: Root;
let node: HTMLDivElement;
const sheet = () => native.props as SheetProps;
const press = async (label: string) => {
  const button = node.querySelector<HTMLElement>(`[aria-label="${label}"]`);
  expect(button, label).toBeTruthy();
  await act(async () => button!.click());
};
beforeEach(() => { native.props = null; native.mounted = false; node = document.createElement('div'); document.body.append(node); root = createRoot(node); });
afterEach(async () => { await act(async () => root.unmount()); node.remove(); });

function Period() {
  const [value, setValue] = useState('30d');
  return React.createElement(Picker, { label: 'Período', value, onChange: setValue, options: [{ key: '1d', label: '1 dia' }, { key: '30d', label: '30 dias' }] });
}

it('escolher marca a opção na hora, pede para a folha fechar e só desmonta depois que ela sai', async () => {
  await act(async () => root.render(React.createElement(Period)));
  expect(native.mounted).toBe(false);
  await press('Período: 30 dias');
  expect(sheet().open).toBe(true);
  await press('1 dia');
  expect(sheet().open).toBe(false);
  expect(native.mounted).toBe(true);
  expect(node.querySelector('aside [aria-label="1 dia"] [data-icon="Check"]')).toBeTruthy();
  expect(node.querySelector('aside [aria-label="30 dias"] [data-icon="Check"]')).toBeNull();
  await act(async () => sheet().onDismiss());
  expect(native.mounted).toBe(false);
  expect(node.querySelector('[aria-label="Período: 1 dia"]')).toBeTruthy();
});

it('escolha que fecha a folha só é entregue depois que ela sai, uma vez', async () => {
  const onChange = vi.fn();
  await act(async () => root.render(React.createElement(Choice, { label: 'Dia', options: [{ key: '2026-10-01' }, { key: '2026-10-02' }], values: [], max: 1, closeOnSelect: true, onChange })));
  await press('Dia');
  await press('Dia: 2026-10-01');
  await press('Dia: 2026-10-02');
  expect(sheet().open).toBe(false);
  expect(onChange).not.toHaveBeenCalled();
  await act(async () => sheet().onDismiss());
  expect(onChange).toHaveBeenCalledTimes(1);
  expect(onChange).toHaveBeenCalledWith(['2026-10-01']);
});

it('a folha desce com o último conteúdo quando o dado some ao fechar', async () => {
  const view = (day: string | null) => React.createElement(ReportSheet, { open: day !== null, onDismiss: () => {}, children: day });
  await act(async () => root.render(view('2026-10-01')));
  await act(async () => root.render(view(null)));
  expect(sheet().open).toBe(false);
  expect(node.querySelector('aside')?.textContent).toBe('2026-10-01');
});
