import { useContext } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, {
  FadeInDown,
  FadeOut,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatCountdown } from '@hangar/core';
import type { IconName } from '../../ui/Icon';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { vaultSecondsLeft } from './requestFormat';
import { VAULT_EASE_OUT, VaultEmblem } from './VaultPasskeyParts';

const PRESS_RETENTION = { top: 10, bottom: 10, left: 10, right: 10 };

/** Cartão fechado do pedido do cofre (no chat e na lista de sessões), na mesma linguagem Passkey da folha. */
export function VaultRequestNotice({
  title,
  subtitle,
  subtitleMono = false,
  actionLabel,
  subIcon,
  count,
  expiresAt,
  accessibilityLabel,
  accessibilityHint,
  onPress,
}: {
  title: string;
  subtitle: string;
  subtitleMono?: boolean;
  actionLabel: string;
  subIcon?: IconName;
  count?: number;
  expiresAt?: number;
  accessibilityLabel: string;
  accessibilityHint: string;
  onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const scale = useSharedValue(1);
  const now = useNow(!!expiresAt && !paused);
  const left = vaultSecondsLeft(expiresAt, now);
  const warn = theme.tokens.status.warning;

  const animStyle = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));

  return (
    <Animated.View
      entering={reduced ? undefined : FadeInDown.duration(220).easing(VAULT_EASE_OUT)}
      exiting={reduced ? undefined : FadeOut.duration(150)}
      style={animStyle}
    >
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={accessibilityLabel}
        accessibilityHint={accessibilityHint}
        pressRetentionOffset={PRESS_RETENTION}
        onPressIn={() => {
          if (!reduced) scale.value = withTiming(0.975, { duration: 100, easing: VAULT_EASE_OUT });
        }}
        onPressOut={() => {
          scale.value = withTiming(1, { duration: reduced ? 0 : 160, easing: VAULT_EASE_OUT });
        }}
        onPress={() => {
          haptic.selection();
          onPress();
        }}
        style={[
          styles.card,
          {
            backgroundColor: withAlpha(warn, c.dark ? 0.08 : 0.07),
            borderColor: withAlpha(warn, 0.32),
          },
        ]}
      >
        <VaultEmblem size="sm" subIcon={subIcon} count={count} />
        <View style={styles.body}>
          <View style={styles.topRow}>
            <Text numberOfLines={1} style={[styles.title, { color: c.text }]}>{title}</Text>
            {left !== null ? (
              <Text style={[styles.timer, { color: warn }]}>{formatCountdown(left)}</Text>
            ) : null}
          </View>
          <Text numberOfLines={1} style={[styles.subtitle, subtitleMono ? styles.subtitleMono : null, { color: c.muted }]}>
            {subtitle}
          </Text>
        </View>
        <View style={[styles.cta, { backgroundColor: c.accent }]}>
          <Text style={[styles.ctaText, { color: theme.tokens.text.inverse }]}>{actionLabel}</Text>
        </View>
      </Pressable>
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  card: {
    minHeight: 60,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    marginHorizontal: theme.base.space[3],
    marginVertical: theme.base.space[1],
    paddingVertical: theme.base.space[2],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.lg,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  body: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  topRow: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  title: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  timer: {
    fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.semibold,
    fontVariant: ['tabular-nums'],
  },
  subtitle: { fontSize: theme.base.text.xxs },
  subtitleMono: { fontFamily: theme.base.fontMono },
  cta: {
    paddingVertical: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.full,
    flexShrink: 0,
  },
  ctaText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
