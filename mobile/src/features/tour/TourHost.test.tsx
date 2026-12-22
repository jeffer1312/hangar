// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('react-native-mmkv', () => ({ createMMKV: () => {
  const kept = new Map<string, string>();
  return { getString: (key: string) => kept.get(key), set: (key: string, value: string) => { kept.set(key, value); } };
} }));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  return { useServers: create(() => ({ servers: [], ready: true, vaultReadable: true })), ownServers: (list: unknown[]) => list };
});
vi.mock('../../stores/sessions', async () => {
  const { create } = await import('zustand');
  return { useSessions: create(() => ({ rows: [], byServer: [] })) };
});
vi.mock('../../stores/aparencia', async () => {
  const { create } = await import('zustand');
  return { useAparencia: create(() => ({ homeScreen: 'sessions' })) };
});
vi.mock('../tablet/layout', () => ({ useTabletLandscape: () => false }));
vi.mock('../../net/demo', () => ({ DEMO_BASE_URL: 'http://127.0.0.1:1' }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: vi.fn(), success: vi.fn() } }));
vi.mock('expo-router', async () => {
  const { create } = await import('zustand');
  const usePath = create(() => ({ pathname: '/config/memoria' }));
  return { router: { push: vi.fn() }, usePathname: () => usePath((s) => s.pathname), goTo: (pathname: string) => usePath.setState({ pathname }) };
});

import { MOBILE_TIP_GAP_MS, MOBILE_TIPS } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import * as expoRouter from 'expo-router';
import { anchorsScrolled, publishTips, registerAnchor, registerScroller, unregisterAnchor, useAnchors } from './anchors';
import { useTour } from './store';
import { tourText } from './TourBalloon';
import { TourHost } from './TourHost';

const { goTo } = expoRouter as unknown as { goTo: (pathname: string) => void };
const ROUTES: Record<string, string> = { 'memory-team': '/config/memoria', 'memory-semantic': '/config/memoria/ajustes', 'memory-sync': '/config/memoria/ajustes' };
const anchorOf = (id: string) => MOBILE_TIPS.find((t) => t.id === id)!.anchor;

/** Página falsa: as peças têm uma posição, e rolar move todas, como a rolagem de verdade. */
let pieces: Map<string, { y: number }>;
let scrolled: ReturnType<typeof vi.fn<(dy: number) => void>>;
let cleanups: Array<() => void>;
let root: Root;
let container: HTMLDivElement;
let clock = Date.UTC(2026, 0, 1);

function place(id: string, y: number) {
  const piece = { y };
  const view = { measureInWindow: (done: (x: number, y: number, w: number, h: number) => void) => done(16, piece.y, 340, 48) } as never;
  pieces.set(id, piece);
  registerAnchor(anchorOf(id), view);
  cleanups.push(() => unregisterAnchor(anchorOf(id), view));
}
function publish(open: (id: string) => void, ids = Object.keys(ROUTES)) {
  publishTips({ ids, at: (id) => ROUTES[id], owns: (pathname) => Object.values(ROUTES).includes(pathname), open: (id, pathname) => {
    if (ROUTES[id] !== pathname) goTo(ROUTES[id]);
    open(id);
  } });
}
// Em passos: o `act` só redesenha ao terminar, e um relógio marcado por esse desenho precisa do passo seguinte.
const tick = async (ms: number) => {
  for (let left = ms; left > 0; left -= 250) await act(async () => { await vi.advanceTimersByTimeAsync(Math.min(left, 250)); });
};
const button = (label: string) => [...container.querySelectorAll('button')].find((b) => b.textContent === label);
const press = (label: string) => act(async () => button(label)!.click());
const seen = () => useTour.getState().progress.tips ?? [];

beforeEach(async () => {
  vi.useFakeTimers();
  // O módulo das peças guarda a hora da última rolagem: cada teste começa depois do anterior.
  clock += 86_400_000;
  vi.setSystemTime(clock);
  pieces = new Map();
  cleanups = [];
  scrolled = vi.fn();
  goTo('/config/memoria');
  useTour.setState({ progress: {}, synced: true, planned: true, replay: false, run: null, tips: [...MOBILE_TIPS], tipsHeld: false, tipRun: null });
  cleanups.push(registerScroller({ top: () => 90, by: (dy) => {
    scrolled(dy);
    for (const piece of pieces.values()) piece.y -= dy;
    anchorsScrolled();
  } }));
  container = document.createElement('div');
  root = createRoot(container);
  await act(async () => root.render(createElement(TourHost, { enabled: true })));
});
afterEach(async () => {
  await act(async () => { for (const clean of cleanups) clean(); publishTips(null); });
  await act(async () => root.unmount());
  vi.clearAllTimers();
  vi.useRealTimers();
  expect(useAnchors.getState().onScreen).toEqual([]);
});

it('mostra as dicas da página em sequência, levando até cada peça, e elas não voltam', async () => {
  await act(async () => {
    place('memory-team', 200);
    publish((id) => { if (id === 'memory-semantic') { place('memory-semantic', 300); place('memory-sync', 1500); } });
  });
  await tick(2000);
  expect(container.textContent).toContain(tourText('memory-team').title);
  expect(container.textContent).toContain(m.native_tour_progress({ n: 1, total: 3 }));
  expect(button(m.mobile_tour_tips_skip())).toBeDefined();
  expect(scrolled).not.toHaveBeenCalled();

  await press(m.mobile_tour_tips_next());
  await tick(2000);
  expect(container.textContent).toContain(tourText('memory-semantic').title);
  expect(container.textContent).toContain(m.native_tour_progress({ n: 2, total: 3 }));

  // A última está fora da tela: nada aparece nem escurece antes de a página rolar até ela.
  await press(m.mobile_tour_tips_next());
  expect(container.innerHTML).toBe('');
  await tick(2000);
  expect(scrolled).toHaveBeenCalledTimes(1);
  expect(pieces.get('memory-sync')!.y).toBeLessThan(844);
  expect(container.textContent).toContain(tourText('memory-sync').title);
  expect(button(m.mobile_tour_tips_skip())).toBeUndefined();

  await press(m.native_tour_tip_ok());
  expect([...seen()].sort()).toEqual(['mobile-tip:memory-semantic', 'mobile-tip:memory-sync', 'mobile-tip:memory-team']);
  await act(async () => publish(() => {}));
  await tick(MOBILE_TIP_GAP_MS + 5000);
  expect(container.innerHTML).toBe('');
});

it('Pular dicas na primeira deixa todas vistas', async () => {
  await act(async () => { place('memory-team', 200); publish(() => {}); });
  await tick(2000);
  await press(m.mobile_tour_tips_skip());
  expect(container.innerHTML).toBe('');
  expect(seen()).toHaveLength(3);
});

it('peça que não aparece nunca escurece a tela: a sequência passa para a próxima e ela continua por ver', async () => {
  await act(async () => publish((id) => { if (id === 'memory-semantic') place('memory-semantic', 300); }, ['memory-team', 'memory-semantic']));
  await tick(3000);
  expect(container.innerHTML).toBe('');
  await tick(3500);
  expect(container.textContent).toContain(tourText('memory-semantic').title);
  await press(m.native_tour_tip_ok());
  expect(seen()).toEqual(['mobile-tip:memory-semantic']);
});

it('com a dica desta aba já vista, não leva a pessoa sozinha para outra', async () => {
  const open = vi.fn();
  useTour.setState({ progress: { tips: ['mobile-tip:memory-team'] } });
  await act(async () => { place('memory-team', 200); publish(open); });
  await tick(5000);
  expect(open).not.toHaveBeenCalled();
  await act(async () => { goTo('/config/memoria/ajustes'); place('memory-semantic', 300); });
  await tick(2000);
  expect(container.textContent).toContain(tourText('memory-semantic').title);
});

it('sair antes de ver qualquer dica não segura as da próxima página', async () => {
  await act(async () => { place('memory-team', 200); publish(() => {}); });
  await tick(600);
  expect(useTour.getState().tipRun).not.toBeNull();
  await act(async () => { goTo('/config'); for (const clean of cleanups.splice(1)) clean(); });
  await tick(5000);
  expect(useTour.getState().tipRun).toBeNull();
  expect(useTour.getState().tipsHeld).toBe(false);
  expect(seen()).toEqual([]);
});

it('quem abre direto numa aba sem dica fica nela até ir a uma que tenha', async () => {
  const open = vi.fn();
  await act(async () => { goTo('/config/memoria/sonho'); place('memory-team', 200); publish(open); });
  await tick(5000);
  expect(open).not.toHaveBeenCalled();
  expect(container.innerHTML).toBe('');
  await act(async () => goTo('/config/memoria'));
  await tick(2000);
  expect(container.textContent).toContain(tourText('memory-team').title);
});
