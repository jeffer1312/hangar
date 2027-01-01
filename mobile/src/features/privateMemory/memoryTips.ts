import type { MemoryConfig, MemoryPlaces } from '@hangar/core';
import type { TipPage } from '../tour/anchors';
import { isTab, MEMORY_ROUTES } from './memoryRoutes';

// A ordem é a da sequência: as abas da esquerda para a direita, com a tela empilhada no meio.
const TIP_ROUTES: Record<string, string> = {
  'memory-team': MEMORY_ROUTES.notes,
  'memory-semantic': MEMORY_ROUTES.settings,
  'memory-each-message': MEMORY_ROUTES.search,
  'memory-first-prompt': MEMORY_ROUTES.search,
  'memory-habits': MEMORY_ROUTES.settings,
  'memory-sync': MEMORY_ROUTES.settings,
};

/** As dicas cuja peça existe neste servidor, na ordem em que aparecem. */
export function memoryTipIds({ config, places, canSync }: { config: MemoryConfig | null; places: MemoryPlaces | null; canSync: boolean }): string[] {
  const has: Record<string, boolean> = {
    'memory-team': !!places?.team_supported, 'memory-semantic': !!config,
    'memory-each-message': config?.each_message !== undefined, 'memory-first-prompt': config?.semantic === true && !config.each_message,
    'memory-habits': config?.enabled === true, 'memory-sync': canSync,
  };
  return Object.keys(TIP_ROUTES).filter((id) => has[id]);
}

type Go = { push: (href: never) => void; navigate: (href: never) => void; dismissTo: (href: never) => void };

/** Leva a sequência até a aba ou a tela de cada dica. */
export function memoryTipPage(ids: readonly string[], router: Go): TipPage {
  const routes = new Set(ids.map((id) => TIP_ROUTES[id]));
  return {
    ids,
    at: (id) => TIP_ROUTES[id],
    owns: (pathname) => routes.has(pathname),
    open: (id, pathname) => {
      const route = TIP_ROUTES[id];
      if (!route || route === pathname) return;
      if (!isTab(route)) router.push(route as never);
      else if (!isTab(pathname)) router.dismissTo(route as never);
      else router.navigate(route as never);
    },
  };
}
