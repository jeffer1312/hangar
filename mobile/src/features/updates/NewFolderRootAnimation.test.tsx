// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));

const { NewFolderRootAnimation, frameAt } = await import('./NewFolderRootAnimation');

it('movimento reduzido para com a raiz nova aberta e a linha Nova pasta com o nome digitado', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(NewFolderRootAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.mobile_news_new_folder_home());
    expect(text).toContain(m.native_news_new_folder_root());
    expect(text).toContain(m.native_create_new_folder_where({ pasta: m.native_news_new_folder_root() }));
    expect(text).toContain(m.arquivo_criar_pasta());
    expect(container.querySelector('textarea')?.value).toBe(m.native_news_new_folder_name());
    // Com a linha aberta o botão Nova pasta sai, como no menu compacto real.
    expect(text).not.toContain(m.arquivo_nova_pasta());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro toca no +, abre Clientes, abre Nova pasta, digita, cria e a pasta entra escolhida', () => {
  expect(frameAt(0.3)).toMatchObject({ plus: false, clients: false, form: false, created: false });
  expect(frameAt(1)).toMatchObject({ plus: true, clients: false });
  expect(frameAt(2)).toMatchObject({ plus: false, clients: true, button: false, form: false });
  expect(frameAt(3.2)).toMatchObject({ button: true, form: false });
  expect(frameAt(3.6)).toMatchObject({ form: true, typed: false });
  expect(frameAt(4.5)).toMatchObject({ form: true, typed: true, creating: false });
  expect(frameAt(5.2)).toMatchObject({ form: true, creating: true });
  expect(frameAt(6)).toMatchObject({ form: false, created: true, clients: true });
});
