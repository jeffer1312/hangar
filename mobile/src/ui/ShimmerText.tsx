import { useMemo } from 'react';
import { Animated, Text, View, type StyleProp, type TextStyle } from 'react-native';
import { loopCurve } from './useNativeLoop';

// O brilho do rótulo ao vivo: uma faixa com o alfa destes pontos (posição na
// faixa, alfa).
export const BAND = 72;
const STOPS = [[0, 0], [10.8, 0.12], [25.2, 0.55], [36, 1], [46.8, 0.55], [61.2, 0.12], [72, 0]] as const;
// Recortes da faixa: com 8 a borda dela não aparece como degrau no texto.
const STRIPS = 8;
const STRIP = BAND / STRIPS;

function bandAlpha(u: number): number {
  for (let i = 1; i < STOPS.length; i++) {
    const [x1, a1] = STOPS[i];
    if (u > x1) continue;
    const [x0, a0] = STOPS[i - 1];
    return a0 + ((a1 - a0) * (u - x0)) / (x1 - x0);
  }
  return 0;
}

/** O texto apagado com a faixa clara, que vai de `from` a `to` (borda esquerda dela, em px do começo do texto) a cada passada
 *  de `pass`, o `useLightPass` de quem chama: a mesma luz pode atravessar outra peça antes. `width` é a medida que `onWidth` devolveu.
 *  Fora do Reanimated: rótulo que sai da tela no meio da passada travava o Android por segundos (reanimated#10434). */
export function LitText({ text, style, color, litColor, pass, from, to, running, width, onWidth }: {
  text: string; style?: StyleProp<TextStyle>; color: string; litColor: string;
  pass: Animated.Value; from: number; to: number; running: boolean; width: number; onWidth: (width: number) => void;
}) {
  return (
    <View style={{ flexShrink: 1, minWidth: 0 }} onLayout={(e) => onWidth(e.nativeEvent.layout.width)}>
      <Text style={[style, { color }]} numberOfLines={1}>{text}</Text>
      {running ? (
        <View style={{ position: 'absolute', top: 0, bottom: 0, left: 0, right: 0, overflow: 'hidden' }} pointerEvents="none"
          accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
          {Array.from({ length: STRIPS }, (_, i) => (
            <Strip key={i} offset={i * STRIP} pass={pass} from={from} to={to} width={width} text={text} style={style} color={litColor} />
          ))}
        </View>
      ) : null}
    </View>
  );
}

// Uma janela da faixa: anda com ela e desenha o texto claro deslocado ao contrário, que fica parado no lugar do apagado.
function Strip({ offset, pass, from, to, width, text, style, color }: {
  offset: number; pass: Animated.Value; from: number; to: number; width: number; text: string; style?: StyleProp<TextStyle>; color: string;
}) {
  const [clip, inner] = useMemo(() => {
    const at = (t: number) => from + (to - from) * t + offset;
    return [at, (t: number) => -at(t)].map((curve) => ({ transform: [{ translateX: loopCurve(pass, curve, 1) }] }));
  }, [pass, from, to, offset]);
  return (
    <Animated.View style={[{ position: 'absolute', top: 0, bottom: 0, left: 0, width: STRIP, overflow: 'hidden', opacity: bandAlpha(offset + STRIP / 2) }, clip]}>
      <Animated.Text style={[style, { color, position: 'absolute', top: 0, left: 0, width }, inner]} numberOfLines={1}>{text}</Animated.Text>
    </Animated.View>
  );
}
