import type { AppStateStatus } from 'react-native';

export type ForegroundTransition = {
  /** Verdadeiro enquanto o app não está em segundo plano (`state !== 'background'`). */
  foreground: boolean;
  /** Verdadeiro apenas quando o app volta a `active` depois de ter passado por `background`. */
  returnedFromBackground: boolean;
  /** Verdadeiro apenas quando o app entra em `background` vindo do primeiro plano. */
  enteredBackground: boolean;
};

export interface ForegroundReturnTracker {
  onChange(next: AppStateStatus): ForegroundTransition;
  isForeground(): boolean;
  wasInBackground(): boolean;
}

/**
 * Distingue retorno real do segundo plano (`background -> active`, inclusive passando por `inactive`
 * no iOS) de interrupções rápidas como Central de Controle, Face ID ou alertas (`active -> inactive -> active`).
 */
export function createForegroundReturnTracker(initial: AppStateStatus = 'active'): ForegroundReturnTracker {
  let sawBackground = initial === 'background';
  let foreground = initial !== 'background';

  return {
    onChange(next: AppStateStatus): ForegroundTransition {
      if (next === 'background') {
        const enteredBackground = foreground;
        sawBackground = true;
        foreground = false;
        return { foreground: false, returnedFromBackground: false, enteredBackground };
      }
      if (next === 'active') {
        const returnedFromBackground = sawBackground;
        sawBackground = false;
        foreground = true;
        return { foreground: true, returnedFromBackground, enteredBackground: false };
      }
      // `inactive`/`unknown`/`extension` não pausam conexões nem limpam `sawBackground`.
      return { foreground, returnedFromBackground: false, enteredBackground: false };
    },
    isForeground: () => foreground,
    wasInBackground: () => sawBackground,
  };
}
