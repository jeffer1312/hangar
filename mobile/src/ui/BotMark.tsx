import { useContext, useEffect } from 'react';
import { View } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import Svg, { Path, Rect } from 'react-native-svg';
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
  const running = !reduced && !paused;
  const phase = useSharedValue(0);
  useEffect(() => {
    if (!running) {
      cancelAnimation(phase);
      phase.value = 0;
      return;
    }
    phase.value = 0;
    phase.value = withRepeat(withTiming(1, { duration: SWING_MS, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(phase);
  }, [running, phase]);
  const swing = useAnimatedStyle(() => ({ transform: [{ rotate: `${SWING_DEG * Math.sin(phase.value * 2 * Math.PI)}deg` }] }));
  const stroke = strokeFor(size);
  // A antena gira em volta do ponto onde encosta na cabeça (12, 8): é o centro do quadro de 24×16 dela.
  return (
    <View style={{ width: size, height: size }} pointerEvents="none">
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
