// @vitest-environment happy-dom
import { act, type ComponentProps } from 'react';
import { createRoot } from 'react-dom/client';
import type { LayoutChangeEvent, NativeScrollEvent, NativeSyntheticEvent, ScrollView } from 'react-native';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { useAppearanceSections } from './AppearanceTabs';
import { compactSections, SECTIONS } from './appearanceSections';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const device = vi.hoisted(() => ({ os: 'ios' }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 100 }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('react-native', async (original) => {
  const rn = await original<typeof import('react-native')>();
  return {
    ...rn,
    Platform: { ...rn.Platform, get OS() { return device.os; } },
    Pressable: (props: ComponentProps<typeof rn.Pressable>) =>
      <rn.Pressable {...props} aria-selected={props.accessibilityState?.selected} />,
  };
});

const measure = (y: number, height: number) => ({ nativeEvent: { layout: { y, height } } } as LayoutChangeEvent);
const scrollTo = (y: number) => ({ nativeEvent: {
  contentOffset: { y }, layoutMeasurement: { height: 750 }, contentSize: { height: 3200 }, contentInset: { bottom: 0 },
} } as NativeSyntheticEvent<NativeScrollEvent>);

it.each([['ios', 100], ['android', 0]] as const)('mantém os atalhos e desconta a barra ao pular de seção no %s', async (os, inset) => {
  device.os = os;
  let page: ReturnType<typeof useAppearanceSections>;
  function Page() {
    page = useAppearanceSections();
    return page.floatingHeader ?? page.shortcuts;
  }
  const el = document.createElement('div');
  const root = createRoot(el);
  const scroll = { scrollTo: vi.fn(), scrollToEnd: vi.fn() };
  const tabs = () => [...el.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
  const selected = () => el.querySelector('[role="tab"][aria-selected="true"]')?.textContent;
  try {
    await act(async () => root.render(<Page />));
    const initial = page!;
    initial.scroll.current = scroll as unknown as ScrollView;
    initial.scrollSize.current = { frame: 750, content: 3200 };
    await act(async () => {
      initial.shortcuts.props.onLayout(measure(60, 94));
      initial.at('theme')(measure(420, 170));
      initial.at('reading')(measure(1500, 278));
      initial.at('list')(measure(2110, 640));
      initial.at('tablet')(measure(2762, 406));
    });
    expect(tabs()).toHaveLength(8);
    await act(async () => page.onScroll(scrollTo(1500 - 62 - inset)));
    expect(tabs().map(button => button.textContent)).toEqual([
      m.native_settings_background_group(), m.native_settings_reading_group(), m.native_settings_text_group(),
    ]);
    await act(async () => el.querySelector<HTMLButtonElement>(`[aria-label="${m.config_appearance_show_sections()}"]`)!.click());
    expect(tabs()).toHaveLength(8);
    await act(async () => tabs().find(b => b.textContent === m.config_tema_curto())!.click());
    expect(scroll.scrollTo).toHaveBeenLastCalledWith({ y: 420 - 62 - inset, animated: false });
    await act(async () => page.onScroll(scrollTo(2450)));
    const last = tabs().find(b => b.textContent === m.tablet_landscape());
    expect(selected()).toBe(m.tablet_landscape());
    await act(async () => last!.click());
    expect(scroll.scrollToEnd).toHaveBeenCalledWith({ animated: false });
    await act(async () => page.onScroll(scrollTo(-inset)));
    expect(tabs()).toHaveLength(8);

    // O penúltimo atalho também atinge o fim com a página mais alta.
    initial.scrollSize.current = { frame: 1300, content: 3200 };
    await act(async () => tabs().find(b => b.textContent === m.row_options_title())!.click());
    expect(scroll.scrollToEnd).toHaveBeenCalledTimes(2);
    const end = scrollTo(1900);
    end.nativeEvent.layoutMeasurement.height = 1300;
    await act(async () => page.onScroll(end));
    expect(selected()).toBe(m.row_options_title());
    await act(async () => page.onScroll(scrollTo(1500 - 62 - inset)));
    await act(async () => page.onScroll(end));
    expect(selected()).toBe(m.tablet_landscape());

    // Interromper o salto antes de chegar ao fim cancela o destino antigo.
    await act(async () => page.onScroll(scrollTo(-inset)));
    await act(async () => tabs().find(b => b.textContent === m.row_options_title())!.click());
    await act(async () => page.onScroll(scrollTo(1000)));
    await act(async () => page.onScrollBeginDrag());
    await act(async () => page.onScroll(scrollTo(900)));
    await act(async () => page.onScroll(end));
    expect(selected()).toBe(m.tablet_landscape());
  } finally {
    await act(async () => root.unmount());
  }
});

it('a faixa estreita preserva o atalho da seção visível', () => {
  for (const key of SECTIONS) expect(compactSections(key, true)).toEqual([key]);
});
