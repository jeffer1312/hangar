import { useContext, useEffect, useRef } from 'react';
import { AccessibilityInfo, Platform, Pressable, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useKeyboardState } from 'react-native-keyboard-controller';
import Animated, { useAnimatedStyle, useReducedMotion, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/shallow';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { TourAnchor } from '../tour/TourAnchor';
import { useLiveVoice } from './liveVoiceStore';
import { DOCK_ORB, VoiceOrb, useOrbLevel } from './VoiceOrb';
import { useVoiceOrb } from './voiceOrbStore';
import { measureVoiceOrb, registerVoiceOrb } from './voiceAnchors';
import { voiceLevels } from './voiceLevels';
import { VOICE_ORB_COMPACT } from './VoiceOrbSlot';
import type { VoiceOrbTone } from './voiceOrbModel';

const COMPACT_ORB = 15;
/** Janela baixa (deitado): a orbe inteira deixaria a conversa sem altura. */
const LOW_WINDOW = 520;
const FONT_CAP = 1.3;
const FADE_MS = 200;
/** O que o leitor de tela ouve sozinho; as falas da conversa, não: ele falaria por cima delas. */
const SPOKEN: ReadonlySet<VoiceOrbTone> = new Set<VoiceOrbTone>(['ok', 'warn', 'error', 'quiet']);

/** A orbe da tela que tem campo embaixo: some do desenho quando outra tela a cobre, sem mudar o tamanho da de baixo. */
export function ScreenOrbDock({ tight = false }: { tight?: boolean }) {
  return <OrbDock active={useIsFocused()} tight={tight} />;
}

/** A das outras telas, no pé do app. Com o teclado aberto fica atrás dele: ali não há campo da voz para proteger. */
export function RootOrbDock() {
  return <OrbDock active root insets={useSafeAreaInsets()} />;
}

/** `insets`: as margens seguras, só onde a tela em volta não as deu. */
function OrbDock({ active, root = false, tight = false, insets }: { active: boolean; root?: boolean; tight?: boolean; insets?: { bottom: number; left: number; right: number } }) {
  const { theme } = useUnistyles();
  const look = useVoiceOrb((s) => s.look);
  const born = useVoiceOrb((s) => s.born);
  const inCall = useLiveVoice((s) => s.view.phase === 'connecting' || s.view.phase === 'live');
  // O ditado segura o microfone: o botão não muda nada.
  const muteHeld = useLiveVoice((s) => !!s.view.dictating);
  const muted = useLiveVoice((s) => s.view.muted) || muteHeld;
  const unfulfilled = useLiveVoice(useShallow((s) => {
    const item = s.view.state?.unfulfilled;
    return item ? { id: item.id, action: item.action, dismiss: item.dismiss } : null;
  }));
  const sheetOpen = useLiveVoice((s) => s.open);
  const parentPaused = useContext(WorkingMarkPaused);
  const paused = parentPaused || !active || sheetOpen;
  const reduced = useReducedMotion();
  const keyboard = useKeyboardState((s) => s.isVisible);
  const { height } = useWindowDimensions();
  const level = useOrbLevel(voiceLevels, look?.form ?? 'idle');
  const orb = useRef<View | null>(null);
  const fade = useAnimatedStyle(() => ({ opacity: reduced ? 1 : withTiming(born ? 1 : 0, { duration: FADE_MS }) }), [reduced, born]);

  useEffect(() => (active ? registerVoiceOrb(orb) : undefined), [active]);

  const title = look?.title ?? '';
  const spoken = look && SPOKEN.has(look.tone) ? [title, look.detail].filter(Boolean).join('. ') : '';
  useEffect(() => {
    // Região viva só existe no Android; no iPhone o VoiceOver precisa do anúncio.
    if (spoken && !paused && Platform.OS === 'ios') AccessibilityInfo.announceForAccessibility(spoken);
  }, [spoken, paused]);

  if (!look) return null;
  const store = useLiveVoice.getState();
  const compact = tight || height < LOW_WINDOW || (keyboard && !root);
  const tones: Record<VoiceOrbTone, string> = { plain: theme.tokens.text.primary, you: theme.tokens.accent.base, ok: theme.tokens.status.success,
    warn: theme.tokens.status.warning, error: theme.tokens.status.error, quiet: theme.tokens.text.muted };
  const radius = compact ? COMPACT_ORB : DOCK_ORB;
  const warned = look.tone === 'warn';
  // Os botões só acompanham o texto do aviso deles. Em uma linha não cabem com o nome da sessão: quem responde é a folha.
  const ask = inCall && !compact && warned && look.form === 'warn' ? unfulfilled : null;
  const openSheet = () => useLiveVoice.setState({ open: true });
  const edges = insets && { paddingLeft: Math.max(insets.left, theme.base.space[4]), paddingRight: Math.max(insets.right, theme.base.space[4]) };
  const bottom = insets?.bottom ?? 0;

  const orbButton = <TourAnchor id={born && !root && !compact ? 'voice-orb' : null}><Pressable onPress={openSheet} hitSlop={compact ? 8 : 4} accessibilityRole="button"
    accessibilityLabel={`${m.live_voice_open()}: ${title}`} style={({ pressed }) => pressed && !reduced ? styles.pressed : undefined}>
    <View ref={orb} collapsable={false} onLayout={active ? () => { void measureVoiceOrb(); } : undefined} style={{ opacity: born ? 1 : 0 }}>
      <VoiceOrb form={look.form} radius={radius} level={level} />
    </View>
  </Pressable></TourAnchor>;
  const muteLabel = muteHeld ? m.native_live_voice_dictation_hold_short() : muted ? m.live_voice_unmute() : m.live_voice_mute();
  const mute = inCall ? <Round icon={muted ? 'MicOff' : 'Mic'} label={muteLabel} onPress={store.toggleMute} disabled={muteHeld} on={muted} compact={compact} /> : null;
  // A falha fica até a pessoa ver e fechar; na chamada, o mesmo lugar encerra.
  const end = <Round icon="X" label={inCall ? m.live_voice_stop() : m.native_close()} danger={inCall} compact={compact}
    onPress={() => { void measureVoiceOrb(); if (inCall) void store.stop(); else store.dismiss(); }} />;
  // A fala cresce para a direita: o que importa é o fim dela. Aviso e falha aparecem inteiros.
  const cut = look.tone === 'you' || look.form === 'speak' ? 'head' : 'tail';
  const live = spoken ? 'polite' : 'none';
  const long = warned || look.tone === 'error';
  // Em uma linha, o aviso mostra o que diz de qual sessão é.
  const line = warned && look.detail ? look.detail : title;
  const caption = compact ? <Pressable onPress={openSheet} accessibilityRole="button" accessibilityLabel={line} accessibilityLiveRegion={live} style={styles.captionCompact}>
    <Text style={[styles.title, styles.left, long && styles.small, { color: tones[look.tone] }]} maxFontSizeMultiplier={FONT_CAP}
      numberOfLines={long ? 2 : 1} ellipsizeMode={cut}>{line}</Text>
  </Pressable> : <View style={styles.caption} accessibilityLiveRegion={live}>
    <Text style={[styles.title, { color: tones[look.tone] }]} maxFontSizeMultiplier={FONT_CAP} numberOfLines={look.tone === 'error' ? 3 : 1} ellipsizeMode={cut}>{title}</Text>
    {look.detail ? <Text style={styles.detail} numberOfLines={3} maxFontSizeMultiplier={FONT_CAP}>{look.detail}</Text> : null}
  </View>;
  const answers = ask ? <View style={styles.answers}>
    {ask.action ? <Answer label={ask.action} primary onPress={() => store.resolveUnfulfilled(ask.id, true)} /> : null}
    <Answer label={ask.dismiss} onPress={() => store.resolveUnfulfilled(ask.id, false)} />
  </View> : null;

  return (
    <WorkingMarkPaused.Provider value={paused}>
      {compact ? <View testID="voice-orb-compact" style={[styles.compact, edges, bottom > 0 && { marginBottom: bottom }]}>
        {orbButton}
        <Animated.View style={[styles.compactRest, fade]}>{caption}{mute}{end}</Animated.View>
      </View> : <View testID="voice-orb-dock" style={[styles.dock, edges, bottom > 0 && { paddingBottom: bottom }]}>
        <Animated.View style={fade}>{caption}{answers}</Animated.View>
        <View style={styles.controls}>
          <Animated.View style={[styles.side, fade]}>{mute}</Animated.View>
          {orbButton}
          <Animated.View style={[styles.side, fade]}>{end}</Animated.View>
        </View>
      </View>}
    </WorkingMarkPaused.Provider>
  );
}

function Round({ icon, label, onPress, disabled = false, on = false, danger = false, compact }: {
  icon: IconName; label: string; onPress: () => void; disabled?: boolean; on?: boolean; danger?: boolean; compact: boolean;
}) {
  const { theme } = useUnistyles();
  return <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ selected: on, disabled }}
    style={({ pressed }) => [styles.round, compact && styles.roundCompact, on && styles.roundOn, danger && styles.roundDanger, disabled && styles.disabled, pressed && styles.pressed]}>
    <Icon name={icon} size={compact ? 20 : 22} color={danger ? theme.ink.onStatus : on ? theme.tokens.bg.base : theme.tokens.text.primary} />
  </Pressable>;
}

function Answer({ label, onPress, primary = false }: { label: string; onPress: () => void; primary?: boolean }) {
  return <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} hitSlop={{ top: 2, bottom: 2 }}
    style={({ pressed }) => [styles.answer, primary && styles.answerPrimary, pressed && styles.pressed]}>
    <Text style={[styles.answerText, primary && styles.answerTextPrimary]} numberOfLines={1} maxFontSizeMultiplier={FONT_CAP}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  dock: { paddingTop: theme.base.space[1.5], paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[3] },
  caption: { minHeight: 44, justifyContent: 'flex-end', alignItems: 'center', marginBottom: theme.base.space[2] },
  title: { ...theme.type.control, fontSize: theme.base.text.base, textAlign: 'center' },
  detail: { ...theme.type.meta, color: theme.tokens.text.secondary, textAlign: 'center' },
  controls: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center' },
  // O respiro até a orbe é o do brilho dela.
  side: { width: 48, marginHorizontal: theme.base.space[10] },
  round: { width: 48, height: 48, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.bg.elevated },
  roundCompact: { width: 44, height: 44 },
  roundOn: { backgroundColor: theme.tokens.text.primary },
  roundDanger: { backgroundColor: theme.tokens.status.error },
  disabled: { opacity: 0.5 },
  pressed: { transform: [{ scale: 0.92 }] },
  answers: { flexDirection: 'row', justifyContent: 'center', gap: theme.base.space[2], marginBottom: theme.base.space[2] },
  answer: { minHeight: 40, paddingHorizontal: theme.base.space[4], alignItems: 'center', justifyContent: 'center', flexShrink: 1,
    borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: theme.tokens.bg.elevated },
  answerPrimary: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.base },
  answerText: { ...theme.type.control, color: theme.tokens.text.primary },
  answerTextPrimary: { color: theme.ink.onAction },
  compact: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: VOICE_ORB_COMPACT, paddingHorizontal: theme.base.space[4] },
  compactRest: { flex: 1, minWidth: 0, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  captionCompact: { flex: 1, minWidth: 0, minHeight: 44, justifyContent: 'center' },
  left: { textAlign: 'left' },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
}));
