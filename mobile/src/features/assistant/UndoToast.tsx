import { useEffect, useRef } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, {
  Easing, ReduceMotion, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming, type EntryExitAnimationFunction,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSettingsColors, withAlpha } from '../config/colors';
import { alphaDoVidro } from '../../ui/Glass';
import { EASE_OUT } from './AssistantPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

/** Quanto tempo o Desfazer fica à vista. */
export const UNDO_MS = 5000;
/** A altura do aviso com o vão: o segundo fica em cima do primeiro. */
export const TOAST_STEP = 56;

const rise: EntryExitAnimationFunction = () => {
  'worklet';
  return {
    initialValues: { opacity: 0, transform: [{ translateY: 24 }] },
    animations: { opacity: withTiming(1, { duration: 200 }), transform: [{ translateY: withTiming(0, { duration: 300, easing: EASE_OUT }) }] },
  };
};
const sink: EntryExitAnimationFunction = () => {
  'worklet';
  return {
    initialValues: { opacity: 1, transform: [{ translateY: 0 }] },
    animations: { opacity: withTiming(0, { duration: 160 }), transform: [{ translateY: withTiming(12, { duration: 200, easing: EASE_OUT }) }] },
  };
};

/** O aviso do descarte, acima do campo: o texto, o Desfazer e a barra que esvazia até ele sumir. `restartAt` novo (outro
 * descarte no mesmo aviso) enche a barra e recomeça o prazo sem a entrada de novo. `level`: quantos avisos há embaixo dele. */
export function UndoToast({ text, restartAt, level = 0, onUndo, onDone }: { text: string; restartAt: number; level?: number; onUndo: () => void; onDone: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const left = useSharedValue(1);
  const done = useRef(onDone);
  done.current = onDone;
  useEffect(() => {
    // A barra é informação (o tempo que falta), não enfeite: corre também com movimento reduzido, que por padrão a zeraria na hora.
    // O aviso que muda de lugar (da folha para a conversa) segue do ponto em que estava.
    const remaining = Math.max(0, restartAt + UNDO_MS - Date.now());
    left.value = remaining / UNDO_MS;
    left.value = withTiming(0, { duration: remaining, easing: Easing.linear, reduceMotion: ReduceMotion.Never });
    const t = setTimeout(() => done.current(), remaining);
    return () => clearTimeout(t);
  }, [restartAt, left]);
  const bar = useAnimatedStyle(() => ({ transform: [{ scaleX: left.value }] }));
  const [r, g, b] = theme.tokens.glass.panelRgb;
  // Âncora de altura zero logo acima do campo: o aviso cresce para cima sem empurrar a conversa.
  return <View style={[styles.anchor, level ? { transform: [{ translateY: -level * TOAST_STEP }] } : null]} pointerEvents="box-none"><View style={styles.wrap} pointerEvents="box-none">
    <Animated.View entering={reduced ? undefined : rise} exiting={reduced ? undefined : sink} accessibilityLiveRegion="polite"
      style={[styles.toast, { backgroundColor: `rgba(${r},${g},${b},${Math.max(0.94, alphaDoVidro(theme, 'modal'))})`, borderColor: c.borderStrong }]}>
      <Text style={styles.text} numberOfLines={2}>{text}</Text>
      <Pressable onPress={onUndo} hitSlop={8} accessibilityRole="button"
        style={({ pressed }) => [styles.undo, { backgroundColor: withAlpha(theme.tokens.text.primary, pressed ? 0.14 : 0.08) }]}>
        <Text style={styles.undoText}>{m.assistant_suggest_undo()}</Text>
      </Pressable>
      <Animated.View style={[styles.bar, { backgroundColor: c.accent }, bar]} />
    </Animated.View>
  </View></View>;
}

const styles = StyleSheet.create((theme) => ({
  anchor: { height: 0, zIndex: 10 },
  wrap: { position: 'absolute', left: 0, right: 0, bottom: 0, alignItems: 'center', paddingBottom: theme.base.space[2] },
  toast: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, maxWidth: '92%', overflow: 'hidden',
    borderWidth: 1, borderRadius: theme.base.radius.md, paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2],
    shadowColor: '#000', shadowOpacity: 0.3, shadowRadius: 16, shadowOffset: { width: 0, height: 8 }, elevation: 6 },
  text: { flexShrink: 1, fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  undo: { minHeight: 32, justifyContent: 'center', borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3] },
  undoText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  // Encolhe da direita para a esquerda: a origem do scaleX fica na borda esquerda.
  bar: { position: 'absolute', left: 0, right: 0, bottom: 0, height: 2, transformOrigin: 'left' },
}));
