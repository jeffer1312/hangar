// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parseVisualPair, visualImageSource, visualPath, visualPercent, visualSizeLabel, type Server, type VisualPair } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-gesture-handler', () => {
  // Gesto encadeado: cada chamada devolve o mesmo objeto; o teste não arrasta nem pinça.
  const chain: unknown = new Proxy({}, { get: () => () => chain });
  return {
    Gesture: { Pan: () => chain, Pinch: () => chain, Tap: () => chain, Race: () => chain, Simultaneous: () => chain },
    GestureDetector: ({ children }: { children: ReactNode }) => children,
    GestureHandlerRootView: ({ children }: { children: ReactNode }) => createElement('div', null, children),
  };
});
// O palco só monta as imagens depois de medido: a View com `onLayout` recebe uma medida ao montar.
vi.mock('react-native', async (original) => {
  const rn = await original<typeof import('react-native')>();
  const { useEffect } = await import('react');
  const View = (props: { onLayout?: (e: unknown) => void }) => {
    useEffect(() => { props.onLayout?.({ nativeEvent: { layout: { x: 0, y: 0, width: 390, height: 600 } } }); }, []);
    return (rn.View as unknown as (p: unknown) => ReactNode)(props);
  };
  return { ...rn, View };
});
// A imagem vira um <img> com a URL e o token da fonte, para o teste ler o que seria buscado.
vi.mock('expo-image', () => ({
  Image: ({ source, placeholder, onError }: { source: { uri: string; headers: Record<string, string> }; placeholder?: { uri: string }; onError?: () => void }) =>
    createElement('img', { src: source.uri, 'data-placeholder': placeholder?.uri, 'data-auth': source.headers.Authorization, onError }),
}));
vi.mock('@react-native-community/slider', () => ({ default: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn() } }));
const servers = vi.hoisted(() => ({ servers: [{ id: 'srv', label: 'pc', baseUrl: 'http://pc:8765', token: 'tok' }] }));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((select: (s: typeof servers) => unknown) => select(servers), { getState: () => servers }),
}));
const masks = vi.hoisted(() => ({ calls: [] as unknown[][], next: null as unknown }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  setVisualMasks: async (...args: unknown[]) => { masks.calls.push(args); return masks.next; },
}));

import { VisualCompareSheet } from './VisualCompareSheet';
import { VisualPairLine, VisualThumb, VisualTurnCard } from './VisualCard';
import { _resetVisualForTests, useVisualStore, visualKey } from './store';

const pair = (id: string, url: string, extra: Record<string, unknown> = {}): VisualPair => parseVisualPair({
  id, url, source: 'auto', created_at: 1, width: 1280, height: 800, before_bytes: 182_000, after_bytes: 190_000,
  changed: 0.142, regions: [{ x: 1, y: 1, w: 2, h: 2 }, { x: 5, y: 5, w: 2, h: 2 }], masks: [], ...extra,
})!;
const first = pair('a', 'http://localhost:5173/pedidos', { masks: [{ x: 0, y: 0, w: 10, h: 10 }] });
const second = pair('b', 'http://localhost:5173/pedidos/novo', { source: 'tool', changed: 0.03 });

let root: Root;
let container: HTMLDivElement;
beforeEach(() => {
  _resetVisualForTests();
  masks.calls = [];
  useVisualStore.setState({ entries: { [visualKey('srv', 'sess')]: {
    listing: { enabled: true, session: null, pairs: [first, second] }, error: null, loading: false,
  } } });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(() => act(() => root.unmount()));
const srv = servers.servers[0] as Server;
const src = (p: VisualPair, image: 'before' | 'after' | 'diff') => visualImageSource(srv, 'sess', p, image).uri;
const images = () => [...container.querySelectorAll('img')].map((img) => img.getAttribute('src'));
const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label);

describe('VisualCompareSheet', () => {
  const open = (index = 0, onIndex = vi.fn(), onClose = vi.fn()) => {
    act(() => root.render(createElement(VisualCompareSheet, { serverId: 'srv', name: 'sess', ids: ['a', 'b'], index, onIndex, onClose })));
    return { onIndex, onClose };
  };

  it('abre no Arrastar com o caminho, a posição, os tamanhos e a dica da pinça', () => {
    open();
    expect(container.textContent).toContain('/pedidos');
    expect(container.textContent).toContain(m.work_review_position({ index: 1, total: 2 }));
    expect(container.textContent).toContain(m.work_review_drag_hint());
    expect(container.textContent).toContain(m.visual_before_size({ size: visualSizeLabel(first, 'before') }));
    expect(container.textContent).toContain(m.visual_after_size({ size: visualSizeLabel(first, 'after') }));
    expect(container.textContent).toContain(m.visual_pinch_hint());
    expect(container.querySelector(`[role="radio"][aria-label="${m.visual_mode_swipe()}"]`)).not.toBeNull();
  });

  it('cada modo monta no palco medido as imagens do par', () => {
    open();
    expect(images()).toEqual([src(first, 'before'), src(first, 'after')]);
    // Enquanto o original baixa, aparece a miniatura que o cartão já buscou (58 pt na escala 3 do mock).
    expect([...container.querySelectorAll('img')].map((img) => img.getAttribute('data-placeholder')))
      .toEqual([`${src(first, 'before')}?w=174`, `${src(first, 'after')}?w=174`]);
    act(() => button(m.visual_mode_side())!.click());
    expect(images()).toEqual([src(first, 'before'), src(first, 'after')]);
    act(() => button(m.visual_mode_onion())!.click());
    expect(images()).toEqual([src(first, 'before'), src(first, 'after')]);
    act(() => button(m.visual_mode_diff())!.click());
    expect(images()).toEqual([src(first, 'diff')]);
  });

  it('Diferença mostra quanto mudou em âmbar, as regiões, a máscara e a nota do turno automático', () => {
    open();
    act(() => button(m.visual_mode_diff())!.click());
    expect(container.textContent).toContain(m.visual_diff_stat({ pct: visualPercent(first.changed) }));
    expect(container.textContent).toContain(m.visual_regions({ count: 2 }));
    expect(container.textContent).toContain(m.visual_masked_one());
    expect(container.textContent).toContain(m.visual_agent_note());
    expect(container.textContent).not.toContain(m.work_review_drag_hint());
  });

  it('limpar máscaras grava a lista vazia e troca o par no store', async () => {
    masks.next = { ...first, masks: [] };
    open();
    act(() => button(m.visual_mode_diff())!.click());
    expect(images()).toEqual([src(first, 'diff')]);
    // A gravação é uma cadeia de promessas já resolvidas: algumas voltas de microtarefa bastam.
    await act(async () => {
      button(m.visual_mask_clear())!.click();
      for (let turn = 0; turn < 5; turn++) await Promise.resolve();
    });
    expect(masks.calls[0]?.slice(1)).toEqual(['sess', 'a', []]);
    expect(useVisualStore.getState().entries[visualKey('srv', 'sess')]?.listing?.pairs[0].masks).toEqual([]);
    expect(button(m.visual_mask_clear())).toBeUndefined();
    // A diferença sem a máscara é outra imagem: a URL muda para o aparelho não mostrar a guardada.
    expect(images()).toEqual([src({ ...first, masks: [] }, 'diff')]);
    expect(src({ ...first, masks: [] }, 'diff')).not.toBe(src(first, 'diff'));
  });

  it('anterior e próxima dão a volta; fechar fecha', () => {
    const { onIndex, onClose } = open(1);
    expect(container.textContent).toContain('/pedidos/novo');
    act(() => button(m.work_review_next_short())!.click());
    expect(onIndex).toHaveBeenLastCalledWith(0);
    act(() => button(m.work_review_previous_short())!.click());
    expect(onIndex).toHaveBeenLastCalledWith(0);
    act(() => button(m.native_close())!.click());
    expect(onClose).toHaveBeenCalled();
  });

  it('par que saiu da lista fecha a folha', () => {
    const onClose = vi.fn();
    act(() => root.render(createElement(VisualCompareSheet, { serverId: 'srv', name: 'sess', ids: ['sumiu'], index: 0, onIndex: vi.fn(), onClose })));
    expect(onClose).toHaveBeenCalled();
  });
});

describe('VisualThumb', () => {
  const thumb = (uri: string, token: string) =>
    act(() => root.render(createElement(VisualThumb, { source: { uri, headers: { Authorization: `Bearer ${token}` } }, width: 58, ratio: 0.6 })));

  it('a falha vale só para a fonte que falhou: outra URL ou outro token volta a buscar', () => {
    thumb('http://pc/a.png', 'tok');
    act(() => { container.querySelector('img')!.dispatchEvent(new Event('error')); });
    expect(container.querySelector('img')).toBeNull();
    thumb('http://pc/a.png', 'tok');
    expect(container.querySelector('img')).toBeNull();
    thumb('http://pc/b.png', 'tok');
    expect(images()).toEqual(['http://pc/b.png']);
    act(() => { container.querySelector('img')!.dispatchEvent(new Event('error')); });
    thumb('http://pc/b.png', 'novo');
    expect(container.querySelector('img')?.getAttribute('data-auth')).toBe('Bearer novo');
  });
});

describe('VisualPairLine', () => {
  // Escala 3 do mock: 58 pt no cartão da conversa e 92 pt na aba Revisão.
  it.each([[58, 174], [92, 276]])('miniatura de %i pt pede %i px ao servidor', (thumb, pixels) => {
    act(() => root.render(createElement(VisualPairLine, { pair: first, server: srv, name: 'sess', index: 0, thumb, onPress: vi.fn() })));
    expect(images()).toEqual([`${src(first, 'before')}?w=${pixels}`, `${src(first, 'after')}?w=${pixels}`]);
  });
});

describe('VisualTurnCard', () => {
  it('título com a contagem e uma linha por tela; tocar abre naquela tela', () => {
    const onOpen = vi.fn();
    act(() => root.render(createElement(VisualTurnCard, { pairs: [first, second], serverId: 'srv', sessionName: 'sess', onOpen })));
    expect(container.textContent).toContain(m.visual_card_title({ count: 2 }));
    expect(container.textContent).toContain(visualPercent(second.changed));
    act(() => button(`${visualPath(second.url)}, ${m.visual_changed({ pct: visualPercent(second.changed) })}`)!.click());
    expect(onOpen).toHaveBeenLastCalledWith(['a', 'b'], 1);
    act(() => button(m.visual_card_title({ count: 2 }))!.click());
    expect(onOpen).toHaveBeenLastCalledWith(['a', 'b'], 0);
  });

  it('uma tela só usa o título no singular', () => {
    act(() => root.render(createElement(VisualTurnCard, { pairs: [first], serverId: 'srv', sessionName: 'sess', onOpen: vi.fn() })));
    expect(container.textContent).toContain(m.visual_card_title_one());
    expect(button(m.visual_card_dismiss())).toBeUndefined();
  });

  it('botão dispensar chama onDismiss com os ids do cartão sem abrir a comparação', () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    act(() => root.render(createElement(VisualTurnCard, { pairs: [first, second], serverId: 'srv', sessionName: 'sess', onOpen, onDismiss })));
    act(() => button(m.visual_card_dismiss())!.click());
    expect(onDismiss).toHaveBeenCalledTimes(1);
    expect(onDismiss).toHaveBeenCalledWith(['a', 'b']);
    expect(onOpen).not.toHaveBeenCalled();
  });
});
