import { useEffect, useState } from 'react';
import { ActivityIndicator, Pressable, Text, View, type LayoutChangeEvent } from 'react-native';
import Animated, {
  Easing,
  FadeIn,
  FadeOut,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withSequence,
  withSpring,
  withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatCountdown } from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { useNow } from '../../ui/useNow';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { vaultSecondsLeft } from './requestFormat';

export const VAULT_EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);
const URGENT_SECONDS = 25;
const PRESS_RETENTION = { top: 12, bottom: 12, left: 12, right: 12 };
const SEG_HIT_SLOP = { top: 4, bottom: 4, left: 0, right: 0 };

/** Emblema Passkey em duas camadas: squircle âmbar + mini-selo contextual (ou contagem na lista). */
export function VaultEmblem({
  size = 'lg',
  subIcon,
  count,
}: {
  size?: 'sm' | 'md' | 'lg';
  subIcon?: IconName;
  count?: number;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const warn = theme.tokens.status.warning;
  const isSm = size === 'sm';
  const isMd = size === 'md';
  const keySize = isSm ? 18 : isMd ? 22 : 24;
  const subSize = isSm ? 10 : 12;
  return (
    <View style={[styles.emblemStage, isSm ? styles.stageSm : isMd ? styles.stageMd : styles.stageLg]}>
      {!isSm ? <View style={[styles.emblemHalo, { backgroundColor: withAlpha(warn, c.dark ? 0.14 : 0.10) }]} /> : null}
      <View
        style={[
          styles.emblemSquircle,
          isSm ? styles.squircleSm : isMd ? styles.squircleMd : styles.squircleLg,
          { backgroundColor: withAlpha(warn, c.dark ? 0.14 : 0.12), borderColor: withAlpha(warn, 0.30) },
        ]}
      >
        <Icon name="KeyRound" size={keySize} color={warn} />
        {count && count > 1 ? (
          <View
            style={[
              styles.subBadge,
              styles.countBadge,
              { backgroundColor: warn, borderColor: theme.tokens.bg.base },
            ]}
          >
            <Text maxFontSizeMultiplier={1.3} style={[styles.countText, { color: theme.tokens.text.inverse }]}>{count}</Text>
          </View>
        ) : subIcon ? (
          <View
            style={[
              styles.subBadge,
              isSm ? styles.subBadgeSm : styles.subBadgeLg,
              {
                backgroundColor: theme.tokens.bg.elevated,
                borderColor: c.borderStrong,
              },
            ]}
          >
            <Icon name={subIcon} size={subSize} color={c.text} />
          </View>
        ) : null}
      </View>
    </View>
  );
}

/** Relógio discreto em tabular-nums; só ganha destaque âmbar abaixo de 25 s. */
export function VaultTimerChip({ expiresAt, now }: { expiresAt?: number; now?: number }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const ticking = useNow(now === undefined && !!expiresAt);
  const left = vaultSecondsLeft(expiresAt, now ?? ticking);
  if (left === null) return null;
  const urgent = left <= URGENT_SECONDS;
  const warn = theme.tokens.status.warning;
  return (
    <View
      style={[
        styles.timerChip,
        urgent
          ? { backgroundColor: withAlpha(warn, 0.14), borderColor: withAlpha(warn, 0.32) }
          : { backgroundColor: c.inset, borderColor: c.border },
      ]}
    >
      <Icon name="Clock" size={12} color={urgent ? warn : c.faint} />
      <Text style={[styles.timerText, { color: urgent ? warn : c.muted }]}>{formatCountdown(left)}</Text>
    </View>
  );
}

/** Pílula de origem (`sessão · máquina`) com ícone de laptop. */
export function VaultOriginPill({ session, machine }: { session: string; machine: string }) {
  const c = useSettingsColors();
  return (
    <View style={[styles.originPill, { backgroundColor: c.inset, borderColor: c.border }]}>
      <Icon name="Laptop" size={12} color={c.faint} />
      <Text numberOfLines={1} style={[styles.originSession, { color: c.text }]}>{session}</Text>
      {machine ? (
        <>
          <Text style={[styles.originSep, { color: c.faint }]}>·</Text>
          <Text numberOfLines={1} style={[styles.originMachine, { color: c.muted }]}>{machine}</Text>
        </>
      ) : null}
    </View>
  );
}

/** Botão em pílula cheia com retorno físico imediato no onPressIn e morph verde de confirmação. */
export function VaultPillButton({
  label,
  confirmedLabel,
  icon,
  variant = 'primary',
  disabled = false,
  busy = false,
  confirmed = false,
  pressedVisual = false,
  onPress,
}: {
  label: string;
  confirmedLabel?: string;
  icon?: IconName;
  variant?: 'primary' | 'tonalDanger';
  disabled?: boolean;
  busy?: boolean;
  confirmed?: boolean;
  /** Só a animação da novidade, que ilustra o toque em Permitir. */
  pressedVisual?: boolean;
  onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const scale = useSharedValue(1);

  useEffect(() => {
    if (pressedVisual && !reduced) {
      scale.value = withTiming(0.97, { duration: 100, easing: VAULT_EASE_OUT });
    } else if (!pressedVisual) {
      scale.value = withTiming(1, { duration: reduced ? 0 : 140, easing: VAULT_EASE_OUT });
    }
  }, [pressedVisual, reduced, scale]);

  const animStyle = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
  const isPrimary = variant === 'primary';
  const isOff = disabled || busy || confirmed;
  const activeText = confirmed && confirmedLabel ? confirmedLabel : label;

  const bg = confirmed
    ? theme.tokens.status.success
    : isPrimary
      ? disabled
        ? c.inset
        : pressedVisual
          ? theme.tokens.accent.press
          : c.accent
      : pressedVisual
        ? withAlpha(theme.tokens.status.error, 0.16)
        : theme.tokens.fillSubtle;

  // Contraste > 6.5:1 no escuro (`text.inverse` sobre `accent.base`) e > 4.8:1 no claro.
  const fg = confirmed
    ? theme.tokens.text.inverse
    : isPrimary
      ? disabled
        ? c.faint
        : theme.tokens.text.inverse
      : disabled
        ? c.faint
        : theme.tokens.status.error;

  const shownIcon = confirmed ? 'Check' : icon;

  return (
    <Animated.View style={animStyle}>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={activeText}
        accessibilityState={{ disabled: isOff, busy }}
        disabled={isOff}
        pressRetentionOffset={PRESS_RETENTION}
        onPressIn={() => {
          if (!reduced && !isOff) scale.value = withTiming(0.97, { duration: 100, easing: VAULT_EASE_OUT });
        }}
        onPressOut={() => {
          scale.value = withTiming(1, { duration: reduced ? 0 : 160, easing: VAULT_EASE_OUT });
        }}
        onPress={onPress}
        style={[
          styles.pillButton,
          isPrimary ? styles.pillPrimary : styles.pillTonal,
          shownIcon ? styles.pillWithIcon : null,
          { backgroundColor: bg },
        ]}
      >
        {busy ? (
          <ActivityIndicator size="small" color={fg} />
        ) : shownIcon ? (
          <Icon name={shownIcon} size={17} color={fg} />
        ) : null}
        <Text style={[isPrimary ? styles.pillPrimaryText : styles.pillTonalText, { color: fg }]}>{activeText}</Text>
      </Pressable>
    </Animated.View>
  );
}

/** Caixa de erro com shake horizontal sutil ao aparecer (desligado com movimento reduzido). */
export function VaultErrorBanner({ text }: { text: string }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const shift = useSharedValue(0);

  useEffect(() => {
    if (!text || reduced) {
      shift.value = 0;
      return;
    }
    shift.value = withSequence(
      withTiming(-4, { duration: 55, easing: VAULT_EASE_OUT }),
      withTiming(4, { duration: 60, easing: VAULT_EASE_OUT }),
      withTiming(-2, { duration: 55, easing: VAULT_EASE_OUT }),
      withTiming(0, { duration: 50, easing: VAULT_EASE_OUT }),
    );
  }, [text, reduced, shift]);

  const animStyle = useAnimatedStyle(() => ({ transform: [{ translateX: shift.value }] }));
  if (!text) return null;
  const err = theme.tokens.status.error;
  return (
    <Animated.View
      entering={reduced ? undefined : FadeIn.duration(160)}
      exiting={reduced ? undefined : FadeOut.duration(120)}
      style={[
        styles.errorBanner,
        animStyle,
        { backgroundColor: withAlpha(err, 0.12), borderColor: withAlpha(err, 0.28) },
      ]}
    >
      <Icon name="CircleAlert" size={16} color={err} />
      <Text selectable accessibilityRole="alert" accessibilityLiveRegion="polite" style={[styles.errorText, { color: err }]}>
        {text}
      </Text>
    </Animated.View>
  );
}

/** Segmented concêntrico (outer radius.md, padding space[1], inner radius.sm) com spring sem overshoot. */
export function VaultSegmented<T extends string>({
  value,
  options,
  disabled,
  onChange,
}: {
  value: T;
  options: readonly [T, string][];
  disabled?: boolean;
  onChange: (next: T) => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const [trackWidth, setTrackWidth] = useState(0);
  const index = Math.max(0, options.findIndex(([k]) => k === value));
  const thumbX = useSharedValue(0);
  const pad = theme.base.space[1];
  const slotWidth = trackWidth > pad * 2 ? (trackWidth - pad * 2) / Math.max(1, options.length) : 0;

  useEffect(() => {
    if (!slotWidth) return;
    const target = index * slotWidth;
    thumbX.value = reduced ? target : withSpring(target, { duration: 240, dampingRatio: 1 });
  }, [index, slotWidth, reduced, thumbX]);

  const thumbStyle = useAnimatedStyle(() => ({
    transform: [{ translateX: thumbX.value }],
  }));

  const onLayout = (e: LayoutChangeEvent) => {
    const w = e.nativeEvent.layout.width;
    if (w > 0 && w !== trackWidth) {
      setTrackWidth(w);
      const sw = (w - pad * 2) / Math.max(1, options.length);
      thumbX.value = index * sw;
    }
  };

  return (
    <View onLayout={onLayout} style={[styles.segTrack, { backgroundColor: theme.tokens.fillSubtle, borderColor: c.border }]}>
      {slotWidth > 0 ? (
        <Animated.View
          pointerEvents="none"
          style={[
            styles.segThumb,
            thumbStyle,
            {
              width: slotWidth,
              backgroundColor: theme.tokens.bg.elevated,
              borderColor: c.border,
            },
          ]}
        />
      ) : null}
      {options.map(([key, label]) => {
        const selected = key === value;
        return (
          <Pressable
            key={key}
            accessibilityRole="button"
            accessibilityLabel={label}
            accessibilityState={{ selected, disabled }}
            hitSlop={SEG_HIT_SLOP}
            disabled={disabled}
            onPress={() => {
              if (selected) return;
              haptic.selection();
              onChange(key);
            }}
            style={[
              styles.segOption,
              slotWidth === 0 && selected
                ? [styles.segFallback, { backgroundColor: theme.tokens.bg.elevated, borderColor: c.border }]
                : null,
            ]}
          >
            <Text style={[styles.segLabel, { color: selected ? c.text : c.muted }]}>{label}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  emblemStage: { position: 'relative', alignItems: 'center', justifyContent: 'center' },
  stageLg: { width: 64, height: 64 },
  stageMd: { width: 56, height: 56 },
  stageSm: { width: 40, height: 40 },
  emblemHalo: {
    position: 'absolute',
    top: -4,
    bottom: -4,
    left: -4,
    right: -4,
    borderRadius: theme.base.radius.xl,
  },
  emblemSquircle: {
    position: 'relative',
    alignItems: 'center',
    justifyContent: 'center',
    borderWidth: 1,
    borderCurve: 'continuous',
  },
  squircleLg: { width: 56, height: 56, borderRadius: theme.base.radius.lg },
  squircleMd: { width: 50, height: 50, borderRadius: theme.base.radius.lg },
  squircleSm: { width: 38, height: 38, borderRadius: theme.base.radius.md },
  subBadge: {
    position: 'absolute',
    right: -3,
    bottom: -3,
    alignItems: 'center',
    justifyContent: 'center',
    borderWidth: 1,
    borderCurve: 'continuous',
  },
  subBadgeLg: { width: 24, height: 24, borderRadius: theme.base.radius.sm },
  subBadgeSm: { width: 18, height: 18, borderRadius: theme.base.radius.xs },
  countBadge: {
    minWidth: 18,
    height: 18,
    paddingHorizontal: theme.base.space[1],
    borderRadius: theme.base.radius.xs,
  },
  countText: {
    fontSize: theme.base.text.xxxs,
    fontWeight: theme.base.weight.bold,
    fontVariant: ['tabular-nums'],
  },
  timerChip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingVertical: theme.base.space[1],
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  timerText: {
    fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.semibold,
    fontVariant: ['tabular-nums'],
  },
  originPill: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    paddingVertical: theme.base.space[1],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    maxWidth: '100%',
  },
  originSession: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
    flexShrink: 1,
  },
  originSep: { fontSize: theme.base.text.xs },
  originMachine: { fontSize: theme.base.text.xs, flexShrink: 1 },
  pillButton: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[5],
  },
  pillWithIcon: {
    paddingLeft: theme.base.space[4],
    paddingRight: theme.base.space[5],
  },
  pillPrimary: { minHeight: 52 },
  pillTonal: { minHeight: 46 },
  pillPrimaryText: {
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
  },
  pillTonalText: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
  errorBanner: {
    flexDirection: 'row',
    alignItems: 'flex-start',
    gap: theme.base.space[2],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  errorText: {
    flex: 1,
    fontSize: theme.base.text.xs,
    lineHeight: 19,
  },
  segTrack: {
    position: 'relative',
    flexDirection: 'row',
    padding: theme.base.space[1],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  segThumb: {
    position: 'absolute',
    top: theme.base.space[1],
    bottom: theme.base.space[1],
    left: theme.base.space[1],
    borderRadius: theme.base.radius.sm,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  segOption: {
    flex: 1,
    minHeight: 36,
    alignItems: 'center',
    justifyContent: 'center',
  },
  segFallback: {
    borderRadius: theme.base.radius.sm,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  segLabel: {
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.semibold,
  },
}));
