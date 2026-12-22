import { tourTipSeen, tourTipsOff, type TourProgress, type TourStep } from '@hangar/core';
import type { TipPage } from './anchors';

/** As dicas de uma página, mostradas de uma vez. `shown`: o balão da vez já apareceu. */
export interface TipRun { tips: TourStep[]; index: number; shown: boolean; page: TipPage | null }

/** As dicas a mostrar nesta página: a ordem publicada por ela ou, sem ordem, as peças que estão na tela. */
export function tipsOfPage(tips: readonly TourStep[], order: readonly string[] | null, onScreen: ReadonlySet<string>, progress: TourProgress): TourStep[] {
  if (tourTipsOff(progress)) return [];
  const unseen = tips.filter((tip) => !tourTipSeen(progress, tip.id));
  if (!order) return unseen.filter((tip) => onScreen.has(tip.anchor));
  return order.flatMap((id) => unseen.find((tip) => tip.id === id) ?? []);
}
