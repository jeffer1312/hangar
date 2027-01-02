// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { Linking, type TextProps } from 'react-native';
import { describe, expect, it, vi } from 'vitest';
import { AskStepper } from '../features/ask/AskStepper';
import { InlineText } from './InlineText';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('../ui/Icon', () => ({ Icon: () => null }));
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAwareScrollView: (await import('react-native')).ScrollView }));
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return { ...native, Text: (props: TextProps) => createElement(native.Text, {
    ...props, ...typeof props.children === 'string' && props.selectable && { 'data-selectable': props.children },
  }) };
});
vi.mock('../stores/aparencia', () => ({ useAparencia: () => 'amber' }));
vi.mock('../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn(), error: vi.fn() } }));

describe('links HTTP(S) no texto do app', () => {
  it('texto sem link mantém o conteúdo selecionável da pergunta', async () => {
    const container = document.createElement('div'); const root = createRoot(container);
    try {
      await act(async () => root.render(createElement(InlineText, { children: 'enunciado' })));
      expect(container.querySelector('[data-selectable]')?.textContent).toBe('enunciado');
    } finally { act(() => root.unmount()); }
  });
  it('pergunta, rótulo, descrição e prévia abrem sem avançar nem selecionar', async () => {
    const open = vi.spyOn(Linking, 'openURL').mockResolvedValue(undefined);
    const url = 'http://127.0.0.1:51942/a_(b)?x=1&y=2#parte';
    const container = document.createElement('div'); const root = createRoot(container);
    const onSubmit = vi.fn();
    await act(async () => root.render(createElement(AskStepper, { scope: 'local-example',
      payload: { interaction_id: 'http-links', questions: [{ header: 'exemplo', question: url, multiSelect: false,
        options: [{ label: `[guia](${url})`, description: url, preview: url }] }] }, onSubmit,
    })));
    try {
      const links = [...container.querySelectorAll<HTMLElement>('[role="link"]')];
      expect(links.map(link => link.textContent)).toEqual([url, 'guia', url, url]);
      for (const link of links) {
        await act(async () => link.click());
        expect(open).toHaveBeenLastCalledWith(url);
        expect(container.querySelector('[role="radio"]')?.getAttribute('aria-checked')).toBe('false');
      }
      expect(onSubmit).not.toHaveBeenCalled();
    } finally { act(() => root.unmount()); }
  });

  it('texto puro conserva caracteres e protocolo restrito não ganha ação', async () => {
    const container = document.createElement('div'); const root = createRoot(container);
    const text = '*literal* https://example.test/fim. ftp://example.test';
    await act(async () => root.render(createElement(InlineText, { plain: true, children: text })));
    try {
      expect(container.textContent).toBe(text);
      expect([...container.querySelectorAll('[role="link"]')].map(link => link.textContent)).toEqual(['https://example.test/fim']);
    } finally { act(() => root.unmount()); }
  });
});
