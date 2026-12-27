import { Pressable } from 'react-native';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withSpring, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';

export function FavoriteStar({ on, label, onPress }: { on: boolean; label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const scale = useSharedValue(1);
  const pop = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
  return <Pressable style={rowStyles.star} accessibilityRole="button" accessibilityLabel={`${on ? m.native_picker_unfavorite() : m.native_picker_favorite()}: ${label}`}
    onPress={() => {
      haptic.selection();
      if (!on && !reduced) scale.value = withSequence(withTiming(0.7, { duration: 80 }), withSpring(1, { duration: 320, dampingRatio: 0.5 }));
      onPress();
    }}>
    <Animated.View style={pop}><Icon name="Star" size={19} filled={on} color={on ? theme.tokens.status.warning : theme.tokens.text.muted} /></Animated.View>
  </Pressable>;
}

/** A linha em cartão do seletor de modelos: as listas se misturam na busca e precisam do mesmo desenho. */
export const rowStyles = StyleSheet.create((theme) => ({
  row: { minHeight: 54, flexDirection: 'row', alignItems: 'center', overflow: 'hidden', backgroundColor: theme.tokens.fillSubtle },
  first: { borderTopLeftRadius: theme.base.radius.xl, borderTopRightRadius: theme.base.radius.xl },
  last: { borderBottomLeftRadius: theme.base.radius.xl, borderBottomRightRadius: theme.base.radius.xl },
  selected: { backgroundColor: theme.tokens.accent.dim },
  hairline: { position: 'absolute', top: 0, left: theme.base.space[4], right: 0, height: 1, backgroundColor: theme.tokens.border.subtle },
  pick: { flex: 1, minWidth: 0, minHeight: 54, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[4], paddingVertical: theme.base.space[2] },
  pressed: { opacity: 0.6 },
  off: { opacity: 0.4 },
  name: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  label: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  labelOn: { fontWeight: theme.base.weight.semibold },
  star: { width: 46, minHeight: 54, alignItems: 'center', justifyContent: 'center' },
}));
