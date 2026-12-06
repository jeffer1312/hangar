import { lazy, Suspense, type ComponentProps } from 'react';
import type { VisualCompareSheet } from './VisualCompareSheet';

// O controle de opacidade é componente nativo: a folha (e ele) só carregam quando alguém abre a comparação.
const Loaded = lazy(() => import('./VisualCompareSheet').then((module) => ({ default: module.VisualCompareSheet })));

export function LazyVisualCompareSheet(props: ComponentProps<typeof VisualCompareSheet>) {
  return <Suspense fallback={null}><Loaded {...props} /></Suspense>;
}
