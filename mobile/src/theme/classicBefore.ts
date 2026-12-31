import { prefs } from '../stores/prefs';

const KEY = 'aparencia.classicBefore';

export const saveClassicBefore = (on: boolean) => prefs.set(KEY, on);

/** Clássico já recolorido segue com as cores anteriores. Decidido uma vez: escolher uma cor depois não troca o resto. */
export function readClassicBefore(): boolean {
  const decided = prefs.getBoolean(KEY);
  if (typeof decided === 'boolean') return decided;
  const recolored = prefs.getString('aparencia.paleta') !== 'neutral'
    && (!!prefs.getString('aparencia.acento') || (prefs.getNumber('aparencia.tinta') ?? 0) > 0);
  saveClassicBefore(recolored);
  return recolored;
}
