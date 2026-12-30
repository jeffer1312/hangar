import { useContext, useMemo } from 'react';
import { Animated, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import Svg, { Path, Rect } from 'react-native-svg';
import { useOnScreen } from './onScreen';
import { loopCurve, useNativeLoop } from './useNativeLoop';
import { WorkingMarkPaused } from './WorkingMark';

// Ciclo e abertura do balanço da antena, os mesmos do `BotMark` do app de PC.
const SWING_MS = 1200;
const SWING_DEG = 15;

// O traço acompanha o tamanho como no `Icon`: o robô fica com o peso dos ícones vizinhos.
const strokeFor = (size: number) => Math.max(1.5, Math.min(2.5, (1.6 * 24) / size));

/** O robô dos agentes (o `Bot` do Lucide) com a antena balançando; parado com movimento reduzido ou fora da vista. */
export function BotMark({ size = 14, color }: { size?: number; color: string }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const { ref: screenRef, onLayout: onScreenLayout, visible } = useOnScreen(!reduced && !paused);
  const phase = useNativeLoop(visible && !reduced && !paused, SWING_MS);
  const swing = useMemo(() => ({ transform: [{ rotate: loopCurve(phase, (t) => `${SWING_DEG * Math.sin(t * 2 * Math.PI)}deg`) }] }), [phase]);
  const stroke = strokeFor(size);
  // A antena gira em volta do ponto onde encosta na cabeça, que é o centro do quadro dela.
  return (
    <View ref={screenRef} onLayout={onScreenLayout} collapsable={false} style={{ width: size, height: size }} pointerEvents="none">
      <Svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} strokeWidth={stroke}
        strokeLinecap="round" strokeLinejoin="round" style={{ position: 'absolute', top: 0, left: 0 }}>
        <Rect width={16} height={12} x={4} y={8} rx={2} />
        <Path d="M2 14h2M20 14h2M15 13v2M9 13v2" />
      </Svg>
      <Animated.View style={[{ position: 'absolute', top: 0, left: 0, width: size, height: (size * 16) / 24 }, swing]}>
        <Svg width={size} height={(size * 16) / 24} viewBox="0 0 24 16" fill="none" stroke={color} strokeWidth={stroke}
          strokeLinecap="round" strokeLinejoin="round">
          <Path d="M12 8V4H8" />
        </Svg>
      </Animated.View>
    </View>
  );
}
