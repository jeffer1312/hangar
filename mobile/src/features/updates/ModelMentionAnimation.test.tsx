// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true, useRouter: () => ({ push: vi.fn() }), router: { push: vi.fn() } }));
vi.mock('@react-native-menu/menu', () => ({ MenuView: ({ children }: { children: ReactNode }) => children }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: () => null }));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((select: (s: { servers: unknown[] }) => unknown) => select({ servers: [] }), { getState: () => ({ servers: [] }), subscribe: () => () => {} }),
}));
// Vidro, campo, onda do ditado, mídia e áudio são nativos.
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Glass', () => ({ Glass: ({ children }: { children: ReactNode }) => createElement('section', null, children) }));
vi.mock('../../ui/MultilineInput', () => ({ MultilineInput: () => null }));
vi.mock('../../ui/RecordingWave', () => ({ RecordingWave: () => null }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMutedMarkdownStyle: () => ({}) }));
vi.mock('../../chat/ImageThumb', () => ({ ImageThumb: () => null }));
vi.mock('../../chat/FileCard', () => ({ FileCard: () => null }));
vi.mock('../../chat/BubbleActions', () => ({ BubbleActions: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { frameAt, ModelMentionAnimation } from './ModelMentionAnimation';

it('movimento reduzido para na mensagem enviada com a etiqueta e no subagente trabalhando', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(ModelMentionAnimation, { width: 340 })));
  try {
    const sentence = container.querySelector(`[aria-label="${m.news_model_mention_sample_before()}Opus 5.6${m.news_model_mention_sample_after()}"]`);
    // A única etiqueta é a da frase: a do campo saiu com o envio.
    const chips = container.querySelectorAll(`[aria-label^="${m.cite_model()}: Opus 5.6"]`);
    expect(chips).toHaveLength(1);
    expect(sentence?.contains(chips[0])).toBe(true);
    const text = container.textContent ?? '';
    expect(text).toContain(m.subagent_group_working({ count: 1 }));
    expect(text).toContain(m.news_model_mention_task());
    expect(text).toContain('0:02');
    expect(text).not.toContain(m.mention_model_auto());
    expect(container.querySelector('section')?.textContent).toBe(m.composer_mensagem_para({ nome: 'Claude' }));
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro digita o @, abre a lista, troca pelo modelo, completa a frase, envia e chama o subagente', () => {
  const at = (t: number) => frameAt(t, 'antes ', ' depois');
  const idle = { query: null, chip: false, sent: false, elapsed: null };
  expect(at(0.2)).toEqual({ ...idle, field: '' });
  // Só o @ e uma letra: a lista de modelos ainda não abre.
  expect(at(0.95)).toEqual({ ...idle, field: 'antes @o' });
  expect(at(2.5)).toEqual({ ...idle, field: 'antes @opus', query: 'opus' });
  expect(at(3.4)).toEqual({ ...idle, field: 'antes Opus 5.6', chip: true });
  expect(at(5.2)).toEqual({ ...idle, field: 'antes Opus 5.6 depois', chip: true });
  expect(at(5.8)).toEqual({ ...idle, field: '', sent: true });
  expect(at(8.6)).toEqual({ ...idle, field: '', sent: true, elapsed: 2 });
});
