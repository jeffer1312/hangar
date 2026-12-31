import { useContext, useEffect, useRef } from 'react';
import { ActivityIndicator, Text, View } from 'react-native';
// Mora nas barras do topo, na faixa de arrasto da gaveta: o Pressable comum perde o toque rápido no Android.
import { Pressable } from 'react-native-gesture-handler';
import Animated, { useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { VoiceBars } from './VoiceBars';
import { registerVoiceButton } from './voiceAnchors';
import { orbAway, useVoiceOrb } from './voiceOrbStore';
import type { LiveVoiceView } from './LiveVoiceSheet';
import * as m from '@hangar/core/src/paraglide/messages';

export interface LiveVoiceButtonProps {
  phase: LiveVoiceView['phase'];
  muted: boolean;
  error: boolean;
  visible: boolean;
  onPress: () => void;
}

export function LiveVoiceButton({ phase, muted, error, visible, onPress }: LiveVoiceButtonProps) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  // A orbe está fora do botão: o lugar fica vazio e guardado até ela voltar.
  const away = useVoiceOrb(orbAway);
  const landed = useVoiceOrb((s) => s.landed);
  const seen = useRef(landed);
  const place = useRef<View | null>(null);
  const scale = useSharedValue(1);
  const bump = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
  useEffect(() => (visible && !paused ? registerVoiceButton(place) : undefined), [visible, paused]);
  useEffect(() => {
    if (seen.current === landed) return;
    seen.current = landed;
    if (!reduced && !paused) scale.value = withSequence(withTiming(1.22, { duration: BUMP_MS }), withTiming(1, { duration: BUMP_MS }));
  }, [landed]);
  if (!visible) return null;
  const live = phase === 'live';
  const status = error ? m.live_voice_error_failed() : phase === 'connecting' ? m.live_voice_connecting()
    : live ? muted ? m.codex_voice_muted() : m.live_voice_live() : m.live_voice_open();
  return (
    <View ref={place} collapsable={false} style={away && styles.away} pointerEvents={away ? 'none' : 'auto'}
      accessibilityElementsHidden={away} importantForAccessibility={away ? 'no-hide-descendants' : 'auto'}>
    <Animated.View style={bump}>
    <Pressable
      onPress={onPress}
      accessibilityRole="button"
      accessibilityLabel={`${m.live_voice_open()}: ${status}`}
      accessibilityState={{ busy: phase === 'connecting' }}
      style={[styles.button, live && styles.live]}
    >
      {phase === 'connecting' ? <ActivityIndicator size="small" color={theme.tokens.accent.base} />
        : live && !muted && !away ? <VoiceBars color={theme.tokens.accent.base} count={4} height={18} />
        : <Icon name={live ? 'MicOff' : 'AudioLines'} size={22} color={live ? theme.tokens.accent.base : undefined} />}
      {error ? <View style={styles.errorDot} accessibilityElementsHidden /> : null}
      {error ? <Text style={styles.errorText}>{m.native_live_voice_error_short()}</Text> : null}
    </Pressable>
    </Animated.View>
    </View>
  );
}

const BUMP_MS = 200;

const styles = StyleSheet.create((theme) => ({
  button: { minWidth: 44, minHeight: 44, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.full,
    alignItems: 'center', justifyContent: 'center', gap: theme.base.space[0.5] },
  away: { opacity: 0 },
  live: { backgroundColor: theme.tokens.accent.dim },
  errorDot: { position: 'absolute', top: 5, right: 5, width: 7, height: 7, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.status.error },
  errorText: { fontSize: theme.base.text.xxs, color: theme.tokens.status.error },
}));
