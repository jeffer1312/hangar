import type { View } from 'react-native';
import { create } from 'zustand';

// Leve de propósito: as telas registram peças e ações daqui sem carregar o estado do tour (preferências, servidores).
const nodes = new Map<string, View>();

/**
 * Quais peças estão na tela, um contador que muda quando alguma se move (o balão mede de novo) e quantas
 * linhas a lista da tela inicial desenha de fato (ocultas, grupos recolhidos e o que a busca tira não contam).
 */
export const useAnchors = create<{ onScreen: string[]; moved: number; homeRows: number | null; scrolls: boolean; tipPage: TipPage | null }>(() => ({
  onScreen: [], moved: 0, homeRows: null, scrolls: false, tipPage: null,
}));

/** Página cujas dicas moram em mais de uma aba ou tela: ela diz a ordem, leva até cada uma e reconhece as próprias rotas. */
export interface TipPage {
  ids: readonly string[];
  /** A rota onde a peça da dica mora. */
  at: (id: string) => string;
  open: (id: string, pathname: string) => void;
  owns: (pathname: string) => boolean;
}

export function publishTips(tipPage: TipPage | null) { useAnchors.setState({ tipPage }); }

/** A rolagem da página em foco: onde o conteúdo começa a aparecer e como andar por ela. */
export interface PageScroller { top: () => number; by: (dy: number, animated: boolean) => void }
let scrollers: PageScroller[] = [];

export function registerScroller(scroller: PageScroller) {
  scrollers = [...scrollers, scroller];
  useAnchors.setState({ scrolls: true });
  return () => {
    scrollers = scrollers.filter((s) => s !== scroller);
    useAnchors.setState({ scrolls: scrollers.length > 0 });
  };
}

export const pageScroller = (): PageScroller | null => scrollers.at(-1) ?? null;

export function setHomeRows(rows: number | null) {
  if (useAnchors.getState().homeRows !== rows) useAnchors.setState({ homeRows: rows });
}

export function registerAnchor(id: string, view: View) {
  nodes.set(id, view);
  const { onScreen } = useAnchors.getState();
  if (!onScreen.includes(id)) useAnchors.setState({ onScreen: [...onScreen, id].sort() });
}

export function unregisterAnchor(id: string, view: View) {
  if (nodes.get(id) !== view) return;
  nodes.delete(id);
  useAnchors.setState({ onScreen: useAnchors.getState().onScreen.filter((a) => a !== id) });
}

export function anchorMoved(id: string) {
  if (nodes.has(id)) useAnchors.setState((s) => ({ moved: s.moved + 1 }));
}

export const anchorNode = (id: string): View | null => nodes.get(id) ?? null;

// Rolagem pede nova medida no máximo a cada SCROLL_MS, com a última sempre feita (a posição em que parou).
const SCROLL_MS = 50;
let scrollTimer: ReturnType<typeof setTimeout> | null = null;
let lastScroll = 0;

/** A lista que contém peças rolou: o anel e o balão acompanham. */
export function anchorsScrolled(now: number = Date.now()) {
  if (scrollTimer || nodes.size === 0) return;
  scrollTimer = setTimeout(() => {
    scrollTimer = null;
    lastScroll = Date.now();
    useAnchors.setState((s) => ({ moved: s.moved + 1 }));
  }, Math.max(0, SCROLL_MS - (now - lastScroll)));
}

let listener: ((stepId: string) => void) | null = null;

/** O estado do tour assina aqui as ações feitas nas telas. */
export function listenTourActions(next: ((stepId: string) => void) | null) { listener = next; }

/** A pessoa fez a ação de um passo (segurou a sessão, tocou na busca…). */
export function reportTourAction(stepId: string) { listener?.(stepId); }
