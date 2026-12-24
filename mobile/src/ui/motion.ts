import { Easing, FadeOut, LinearTransition } from 'react-native-reanimated';

/** A curva de quem entra ou muda de lugar na tela. */
export const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);

// O Reanimated compara estas animações por identidade: criadas a cada desenho, iriam de novo ao nativo.
export const SLIDE = LinearTransition.duration(280).easing(EASE_OUT);
export const FADE_OUT = FadeOut.duration(120);
