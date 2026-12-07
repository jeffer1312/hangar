// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { GroupTagsAnimation } from './GroupTagsAnimation';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('expo-haptics', () => ({ selectionAsync: () => Promise.resolve(), impactAsync: () => Promise.resolve(), ImpactFeedbackStyle: { Medium: 'medium' } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
// A linha real tem testes próprios; aqui basta o nome dela.
vi.mock('../sessions/SessionRow', () => ({ SessionRow: ({ session }: { session: { name: string } }) => createElement('span', null, session.name) }));
// O mock comum não leva `testID` nem o estado marcado ao DOM.
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    View: ({ testID, ...props }: import('react-native').ViewProps) => createElement(native.View, { ...props, ...{ 'data-testid': testID } }),
    Pressable: (props: { accessibilityState?: { checked?: boolean }; children?: ReactNode }) =>
      createElement('button', { 'aria-checked': props.accessibilityState?.checked }, props.children),
  };
});

// O mock padrão do reanimated responde movimento reduzido: o quadro parado é o grupo aberto, com etiqueta e as duas
// melhorias ligadas.
it('para no grupo aberto, com a etiqueta, a faixa do grupo e as melhorias ligadas', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(GroupTagsAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.news_tags_sample_account_work());
    expect(text).toContain(m.news_linked_sample_child_docs());
    expect(text).toContain(m.row_option_group_colors());
    expect(text).toContain(m.row_option_collapsed_summary());
    expect(container.querySelectorAll('[data-testid="group-stripe"]').length).toBe(3);
    expect(container.querySelectorAll('[aria-checked="true"]').length).toBe(2);
  } finally {
    act(() => root.unmount());
  }
});
