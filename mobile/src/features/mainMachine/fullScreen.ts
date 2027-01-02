import { useEffect, useRef } from 'react';
import { Keyboard, useWindowDimensions } from 'react-native';
import { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useUnistyles } from 'react-native-unistyles';
import { scheduleOnRN } from 'react-native-worklets';
import { STAGE_HEIGHT } from './Stage';

const SHEET = Easing.bezierFn(0.32, 0.72, 0, 1);
const MAX_WIDTH = 560;
const ROW = 62;

/** Uma tela cheia com palco, texto, lista e botão: a entrada, a saída e as medidas. `rows`: as linhas que a lista mostra sem rolar. */
export function useFullScreen(rows: number) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { width, height, fontScale } = useWindowDimensions();
  const still = useReducedMotion();

  const lift = useSharedValue(still ? 0 : 1);
  const leaving = useRef(false);
  useEffect(() => {
    Keyboard.dismiss();
    lift.value = still ? 0 : withTiming(0, { duration: 550, easing: SHEET });
  }, [lift, still]);
  const leave = (finish: () => void) => {
    if (leaving.current) return;
    leaving.current = true;
    if (still) { finish(); return; }
    lift.value = withTiming(1, { duration: 450, easing: SHEET }, () => { scheduleOnRN(finish); });
  };
  const slide = useAnimatedStyle(() => ({ transform: [{ translateY: lift.value * height }] }));

  const top = Math.max(insets.top - 8, theme.base.space[3]);
  const bottom = Math.max(insets.bottom, theme.base.space[4]);
  // Letra grande e tela baixa: o palco cede lugar à lista; o botão nunca sai da tela.
  const text = Math.max(1, fontScale);
  const room = (shown: number) => (height - top - 104 * text - 80 - 18 * text - bottom - Math.min(rows, shown) * ROW * text) / STAGE_HEIGHT;
  return {
    leaving, leave, slide, top, bottom, column: Math.min(width, MAX_WIDTH), scale: Math.min(1, Math.max(0.5, room(rows))),
    // Sem lugar nem para o palco pela metade com duas linhas à vista: some, e só o botão fica fora da rolagem.
    roomy: room(2) >= 0.5,
  };
}
