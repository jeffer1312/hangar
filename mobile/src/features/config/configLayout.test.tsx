// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import ConfigLayout from '../../../app/config/_layout';
import { DEVICE_PAGES, SERVER_PAGES } from './settingsCatalog';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Options = { title?: string; headerBackButtonDisplayMode?: string; headerLeft?: () => ReactNode };
type ScreenOptions = (props: { route: { key: string }; navigation: { getState: () => { routes: { key: string }[] } } }) => Options;

const router = vi.hoisted(() => ({ back: vi.fn() }));
// A primeira rota da pilha: `index` quando se entra pelas Configurações, outra quando a página abre direto de fora.
const stack = vi.hoisted(() => ({ root: 'index', screenOptions: null as unknown }));
vi.mock('expo-router', () => ({
  useRouter: () => router,
  Stack: Object.assign(({ children, screenOptions }: { children: ReactNode; screenOptions: ScreenOptions }) => {
    stack.screenOptions = screenOptions;
    return createElement('main', null, children);
  }, {
    Screen: ({ name, options }: { name: string; options: Options }) => {
      const shared = (stack.screenOptions as ScreenOptions)({ route: { key: name }, navigation: { getState: () => ({ routes: [{ key: stack.root }] }) } });
      const merged = { ...shared, ...options };
      return createElement('section', { 'data-route': name, 'data-title': merged.title, 'data-back-display': merged.headerBackButtonDisplayMode },
        merged.headerLeft?.());
    },
  }),
}));
vi.mock('expo-blur', async () => ({ BlurView: (await import('react-native')).View, BlurTargetView: (await import('react-native')).View }));
vi.mock('expo-glass-effect', async () => ({ GlassView: (await import('react-native')).View, isLiquidGlassAvailable: () => false }));

async function render(root: string) {
  stack.root = root;
  router.back.mockClear();
  const container = document.createElement('div');
  const reactRoot = createRoot(container);
  await act(async () => reactRoot.render(createElement(ConfigLayout)));
  const back = (route: string) => container.querySelector<HTMLButtonElement>(`[data-route="${route}"] button[aria-label="${m.comum_voltar()}"]`);
  return { container, back, unmount: () => act(async () => reactRoot.unmount()) };
}

it('Voz tem título na barra e mantém o voltar das configurações', async () => {
  const view = await render('index');
  try {
    expect(view.container.querySelector('[data-route="voice"]')?.getAttribute('data-title')).toBe(m.native_settings_page_voice());
    expect(view.container.querySelector('[data-route="index"]')?.getAttribute('data-title')).toBe(m.config_modal_titulo());
    expect(view.container.querySelector('[data-route="group/[id]"]')).not.toBeNull();
    expect(view.container.querySelector('[data-route="voice"]')?.getAttribute('data-back-display')).toBe('minimal');
    expect(view.back('voice')).toBeNull();
    await act(async () => view.back('index')!.click());
    expect(router.back).toHaveBeenCalledOnce();
  } finally {
    await view.unmount();
  }
});

it('toda página do catálogo tem o próprio nome na barra', async () => {
  const view = await render('index');
  try {
    const pages = [...DEVICE_PAGES, ...SERVER_PAGES].filter((page) => page.route.startsWith('/config/'));
    expect(pages.length).toBeGreaterThan(0);
    for (const page of pages) {
      const name = page.route.slice('/config/'.length);
      const route = view.container.querySelector(`[data-route="${name}"], [data-route="${name}/index"]`);
      expect(route?.getAttribute('data-title'), page.route).toBe(page.title());
    }
  } finally {
    await view.unmount();
  }
});

it('página aberta direto de fora, como raiz da pilha, ganha o voltar', async () => {
  const view = await render('voice');
  try {
    expect(view.back('index')).toBeNull();
    await act(async () => view.back('voice')!.click());
    expect(router.back).toHaveBeenCalledOnce();
  } finally {
    await view.unmount();
  }
});
