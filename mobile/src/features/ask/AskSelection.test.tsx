// @vitest-environment happy-dom
import { act, createElement, type FormEvent } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
import type { PressableProps, TextProps, TextInputProps } from 'react-native';
import * as m from '@hangar/core/src/paraglide/messages';
import { AskStepper } from './AskStepper';
import { OptionButtons } from '../../chat/OptionButtons';
import { semEmoji } from '../../ui/semEmoji';
import { _resetAskDraftsForTests } from './askDraft';

const native = vi.hoisted(() => ({ options: [] as PressableProps[], texts: [] as TextProps[], palette: 'classic' }));
vi.mock('react-native-unistyles', async original => {
  const actual = await original<typeof import('react-native-unistyles')>();
  return { ...actual, useUnistyles: () => {
    const context = actual.useUnistyles();
    return { ...context, theme: { ...context.theme, palette: native.palette } };
  } };
});
vi.mock('react-native-keyboard-controller', async () => ({ KeyboardAwareScrollView: (await import('react-native')).ScrollView }));
vi.mock('react-native', async (original) => {
  const actual = await original<typeof import('react-native')>();
  return { ...actual, Text: (props: TextProps) => {
    native.texts.push(props);
    return createElement(actual.Text, props);
  }, TextInput: (props: TextInputProps) => createElement('input', {
    value: props.value, onInput: (event: FormEvent<HTMLInputElement>) => props.onChangeText?.(event.currentTarget.value),
  }), Pressable: (props: PressableProps) => {
    if (props.accessibilityRole === 'radio' || props.accessibilityRole === 'button') native.options.push(props);
    return createElement(actual.Pressable, props);
  } };
});
vi.mock('../../stores/prefs', () => ({ prefs: { getString: () => undefined, set: vi.fn(), remove: vi.fn() } }));
vi.mock('../../stores/aparencia', () => ({ useAparencia: () => 'accent' }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn(), error: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

describe('perguntas: texto longo', () => {
  it('a pergunta longa sai com letra menor que a curta', async () => {
    const sizeOf = async (question: string) => {
      const root = createRoot(document.createElement('div'));
      try {
        await act(async () => root.render(createElement(AskStepper, {
          scope: 'size-test', payload: { interaction_id: question, questions: [{ header: '', question, multiSelect: false, options: [] }] }, onSubmit: vi.fn(),
        })));
        const styles = native.texts.findLast((props) => props.children === question)?.style as { fontSize?: number }[];
        return Math.max(...styles.map((style) => style.fontSize ?? 0));
      } finally { await act(async () => root.unmount()); }
    };
    const [short, medium, long] = [await sizeOf('Qual?'), await sizeOf('palavra '.repeat(15).trim()), await sizeOf('palavra '.repeat(40).trim())];
    expect(short).toBeGreaterThan(medium);
    expect(medium).toBeGreaterThan(long);
  });
});

describe('perguntas: selecionar sem responder', () => {
  it.each(['classic', 'neutral'])('%s preserva a seleção de texto e só o toque curto avança', async palette => {
    native.palette = palette;
    const el = document.createElement('div'); const root = createRoot(el);
    const onSubmit = vi.fn();
    try {
      await act(async () => root.render(createElement(AskStepper, {
        scope: 'selection-test', payload: { interaction_id: 'copy', questions: [{
          header: 'header', question: 'enunciado', multiSelect: false,
          options: [{ label: 'copy-option', description: 'descricao' }],
        }] }, onSubmit,
      })));
      const option = native.options.find((props) => props.accessibilityRole === 'radio')!;
      for (const text of ['enunciado', 'copy-option', 'descricao']) {
        expect(native.texts.find((props) => props.children === text)?.selectable).toBe(true);
      }
      const write = [...el.querySelectorAll('button')].find((b) => b.textContent === semEmoji(m.askq_digitar_resposta()));
      expect(write?.parentElement?.style.flexDirection).toBe('row');
      expect(write?.parentElement?.textContent).toContain(semEmoji(m.askq_conversar_sobre()));
      await act(async () => write!.click());
      const input = el.querySelector('input')!;
      await act(async () => { input.value = 'rascunho'; input.dispatchEvent(new Event('input', { bubbles: true })); });
      const event = (x: number) => ({ nativeEvent: { pageX: x, pageY: 10 } }) as Parameters<NonNullable<PressableProps['onPress']>>[0];
      await act(async () => { option.onPressIn?.(event(10)); option.onLongPress?.(event(10)); option.onPress?.(event(10)); });
      expect(el.textContent).not.toContain(m.askq_revisar());
      expect(el.querySelector('input')?.value).toBe('rascunho');
      expect(onSubmit).not.toHaveBeenCalled();
      await act(async () => {
        option.onTouchStart?.(event(10)); option.onPressIn?.(event(10));
        option.onTouchMove?.(event(80)); option.onPress?.(event(10));
      });
      expect(el.textContent).not.toContain(m.askq_revisar());
      await act(async () => { option.onTouchStart?.(event(10)); option.onPressIn?.(event(10)); option.onPress?.(event(10)); });
      expect(el.textContent).toContain(m.askq_revisar());
      expect(el.textContent).toContain('enunciado');
      expect(el.textContent).toContain('header');
      expect(el.textContent).toContain('copy-option');
      await act(async () => [...el.querySelectorAll('button')].find(b => b.textContent === m.comum_voltar())!.click());
      expect(el.querySelector('[role="radio"]')?.getAttribute('aria-checked')).toBe('true');
      expect(onSubmit).not.toHaveBeenCalled();
    } finally { await act(async () => root.unmount()); native.options = []; native.texts = []; native.palette = 'classic'; _resetAskDraftsForTests(); }
  });

  it('o fallback não envia ao manter pressionado', async () => {
    const el = document.createElement('div'); const root = createRoot(el);
    const onSelect = vi.fn();
    try {
      await act(async () => root.render(createElement(OptionButtons, {
        question: 'enunciado', options: ['copy-option'], onSelect, onCancel: vi.fn(),
      })));
      // A fronteira nativa entrega esses callbacks; o DOM não reconhece o toque longo do Pressable.
      const props = native.options[0];
      await act(async () => { props.onPressIn?.({} as never); props.onLongPress?.({} as never); props.onPress?.({} as never); });
      expect(onSelect).not.toHaveBeenCalled();
      await act(async () => { props.onPressIn?.({} as never); props.onPress?.({} as never); });
      expect(onSelect).toHaveBeenCalledWith(1, undefined);
    } finally { await act(async () => root.unmount()); native.options = []; native.texts = []; }
  });

  it('selecionar o texto de uma decisão não aprova nem recusa o plano', async () => {
    const root = createRoot(document.createElement('div'));
    const onSelect = vi.fn();
    try {
      await act(async () => root.render(createElement(OptionButtons, {
        question: 'plan', planReview: true, interactionId: 'plan-a',
        options: ['Aprovar plano', 'Continuar planejando', 'Tell Claude what to change'],
        onSelect, onCancel: vi.fn(),
      })));
      for (const label of [m.native_plan_review_approve(), m.native_plan_review_keep()]) {
        const button = native.options.find(props => props.accessibilityLabel === label)!;
        await act(async () => { button.onPressIn?.({} as never); button.onLongPress?.({} as never); button.onPress?.({} as never); });
        expect(onSelect).not.toHaveBeenCalled();
        expect(native.texts.find(props => props.children === label)?.selectable).toBe(true);
      }
    } finally { await act(async () => root.unmount()); native.options = []; native.texts = []; }
  });
});
