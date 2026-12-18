import { useContext, useEffect, useState } from 'react';
import { Text, View, type StyleProp, type TextStyle } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming, type SharedValue } from 'react-native-reanimated';
import { WorkingMarkPaused } from './WorkingMark';

// O brilho do "Pensando" do app de PC (`ThinkingFocus`): uma faixa de 72 pt passa a cada 2,2 s, com o
// alfa destes pontos (posição na faixa, alfa).
const BAND = 72;
const PASS_MS = 2200;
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

/** Texto apagado com uma faixa clara passando pelas letras enquanto `active`; parado, ou com movimento
 *  reduzido, é o texto normal na cor `litColor`. Uma linha só. */
export function ShimmerText({ text, style, color, litColor, active }: {
  text: string; style?: StyleProp<TextStyle>; color: string; litColor: string; active: boolean;
}) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const [width, setWidth] = useState(0);
  const animate = active && !reduced;
  const running = animate && !paused && width > 0;
  const x = useSharedValue(-BAND);
  useEffect(() => {
    if (!running) {
      cancelAnimation(x);
      x.value = -BAND;
      return;
    }
    x.value = -BAND;
    x.value = withRepeat(withTiming(width, { duration: PASS_MS, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(x);
  }, [running, width, x]);
  if (!animate) return <Text style={[style, { color: litColor }]} numberOfLines={1}>{text}</Text>;
  return (
    <View style={{ flexShrink: 1, minWidth: 0 }} onLayout={(e) => setWidth(e.nativeEvent.layout.width)}>
      <Text style={[style, { color }]} numberOfLines={1}>{text}</Text>
      {running ? (
        <View style={{ position: 'absolute', top: 0, bottom: 0, left: 0, right: 0, overflow: 'hidden' }} pointerEvents="none"
          accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
          {Array.from({ length: STRIPS }, (_, i) => (
            <Strip key={i} offset={i * STRIP} x={x} width={width} text={text} style={style} color={litColor} />
          ))}
        </View>
      ) : null}
    </View>
  );
}

// Uma janela da faixa: anda com ela e desenha o texto claro deslocado ao contrário, que fica parado no lugar do apagado.
function Strip({ offset, x, width, text, style, color }: {
  offset: number; x: SharedValue<number>; width: number; text: string; style?: StyleProp<TextStyle>; color: string;
}) {
  const clip = useAnimatedStyle(() => ({ transform: [{ translateX: x.value + offset }] }));
  const inner = useAnimatedStyle(() => ({ transform: [{ translateX: -(x.value + offset) }] }));
  return (
    <Animated.View style={[{ position: 'absolute', top: 0, bottom: 0, left: 0, width: STRIP, overflow: 'hidden', opacity: bandAlpha(offset + STRIP / 2) }, clip]}>
      <Animated.Text style={[style, { color, position: 'absolute', top: 0, left: 0, width }, inner]} numberOfLines={1}>{text}</Animated.Text>
    </Animated.View>
  );
}
