import { useEffect } from 'react';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { Icon } from './Icon';

/** Seta de abrir: aponta para a direita e gira para baixo quando aberto. */
export function DisclosureChevron({ open, size = 13, color }: { open: boolean; size?: number; color: string }) {
  const reduced = useReducedMotion();
  const turn = useSharedValue(open ? 1 : 0);
  useEffect(() => { turn.value = withTiming(open ? 1 : 0, { duration: reduced ? 0 : 150 }); }, [open, reduced, turn]);
  const arrow = useAnimatedStyle(() => ({ transform: [{ rotate: `${90 * turn.value}deg` }] }));
  return <Animated.View style={arrow}><Icon name="ChevronRight" size={size} color={color} /></Animated.View>;
}
