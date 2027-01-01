import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { Pressable, Text, View, type LayoutChangeEvent, type StyleProp, type ViewStyle } from 'react-native';
import Animated, {
  cancelAnimation, Easing, interpolateColor, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withRepeat, withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ThemeTokens } from '@hangar/core';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';

// As curvas do mock: saída rápida que assenta, e a de ida e volta para o que abre e fecha.
export const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);
const EASE_IO = Easing.bezier(0.77, 0, 0.175, 1);

export interface Palette {
  s1: string; s2: string; s3: string; canvas: string; line: string; line2: string; ink: string; sub: string; ter: string;
  acc: string; acc2: string; onAcc: string; ok: string; warn: string; danger: string; accA: (a: number) => string;
  /** Os mesmos tons para quem só aceita o tema, como o Markdown, que pinta o link com o `accentText`. */
  tokens: ThemeTokens; accentText: string;
}
/** As cores escolhidas na Aparência, para tudo o que fica dentro das peças. */
export const PiecePalette = createContext<Palette | null>(null);

/** As cores do mock em tokens do tema: superfícies do vidro, fios, texto e destaque. Dentro das peças do Assistente, as da Aparência. */
export function usePalette(): Palette {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const piece = useContext(PiecePalette);
  return piece ?? {
    s1: superficie(theme, 0.6), s2: superficie(theme, 0.8), s3: c.hover, canvas: c.inset,
    line: c.border, line2: c.borderStrong, ink: c.text, sub: c.muted, ter: c.faint,
    acc: c.accent, acc2: c.accentText, onAcc: theme.ink.onAction, ok: theme.tokens.status.success, warn: theme.tokens.status.warning,
    danger: theme.tokens.status.error, accA: (a: number) => withAlpha(c.accent, a), tokens: theme.tokens, accentText: theme.accentText,
  };
}

/** Entrada da página uma vez: sobe 8 pt e aparece; com movimento reduzido, só aparece. */
export function Reveal({ delay = 0, children, style }: { delay?: number; children: ReactNode; style?: StyleProp<ViewStyle> }) {
  const reduced = useReducedMotion();
  const v = useSharedValue(0);
  useEffect(() => { v.value = withDelay(delay, withTiming(1, { duration: 400, easing: EASE_OUT })); }, [delay, v]);
  const anim = useAnimatedStyle(() => ({ opacity: v.value, transform: [{ translateY: reduced ? 0 : 8 * (1 - v.value) }] }));
  return <Animated.View style={[style, anim]}>{children}</Animated.View>;
}

/** Botão que encolhe ao apertar (0,96 no mock); com movimento reduzido, só a cor do fundo muda. */
export function Tap({ onPress, children, style, scale = 0.96, disabled, label, role = 'button', checked, selected, hitSlop, hint }: {
  onPress?: () => void; children: ReactNode; style?: StyleProp<ViewStyle>; scale?: number; disabled?: boolean; label?: string;
  role?: 'button' | 'radio' | 'switch'; checked?: boolean; selected?: boolean; hitSlop?: number; hint?: string;
}) {
  const reduced = useReducedMotion();
  const s = useSharedValue(1);
  const anim = useAnimatedStyle(() => ({ transform: [{ scale: s.value }] }));
  return (
    <Pressable onPress={onPress} disabled={disabled} hitSlop={hitSlop} accessibilityRole={role} accessibilityLabel={label} accessibilityHint={hint}
      accessibilityState={{ disabled: !!disabled, ...(checked !== undefined ? { checked } : {}), ...(selected !== undefined ? { selected } : {}) }}
      onPressIn={() => { if (!reduced) s.value = withTiming(scale, { duration: 90 }); }}
      onPressOut={() => { s.value = withTiming(1, { duration: reduced ? 0 : 160 }); }}>
      <Animated.View style={[style, anim]}>{children}</Animated.View>
    </Pressable>
  );
}

/** Botão do mock: `plain` com fundo e fio, `ghost` só texto, `primary` no destaque. O `hitSlop` leva o toque aos 44 pt.
 * `a11yLabel`: o nome falado, quando o rótulo sozinho não diz de que item é; `wrap`: o rótulo inteiro, em quantas linhas precisar;
 * `selected`: o `plain` marcado enquanto o que ele abre está à mostra. */
export function Button({ label, a11yLabel, wrap, onPress, kind = 'plain', selected, disabled, busy, icon, hitSlop = 4 }: {
  label: string; a11yLabel?: string; wrap?: boolean; onPress: () => void; kind?: 'plain' | 'ghost' | 'primary'; selected?: boolean; disabled?: boolean; busy?: boolean; icon?: ReactNode; hitSlop?: number;
}) {
  const p = usePalette();
  const look = kind === 'primary' ? { backgroundColor: p.acc, borderColor: p.acc }
    : kind === 'ghost' ? { backgroundColor: 'transparent', borderColor: 'transparent' } : { backgroundColor: selected ? p.accA(0.28) : p.s2, borderColor: p.line2 };
  const color = kind === 'primary' ? p.onAcc : kind === 'ghost' ? (busy ? p.ink : p.sub) : p.ink;
  return (
    <Tap onPress={onPress} disabled={disabled || busy} label={a11yLabel ?? label} selected={selected} hitSlop={hitSlop} style={[styles.btn, wrap && styles.btnWrap, look]}>
      {busy ? <Spinner size={12} /> : icon}
      <Text style={[styles.btnText, wrap && styles.btnTextWrap, { color }]} numberOfLines={wrap ? undefined : 1}>{label}</Text>
    </Tap>
  );
}

/**
 * O interruptor do mock: o polegar estica ao apertar e o trilho acende ligado. `large` é o 51×31 da página Memória,
 * com sombra no polegar e sem o brilho em volta.
 */
export function Toggle({ value, onChange, label, disabled, large, mixed }: {
  value: boolean; onChange: (next: boolean) => void; label: string; disabled?: boolean; large?: boolean;
  /** Parte ligada: o polegar fica no meio e o trilho meio aceso. */
  mixed?: boolean;
}) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const target = mixed ? 0.5 : value ? 1 : 0;
  const on = useSharedValue(target);
  const press = useSharedValue(0);
  useEffect(() => { on.value = withTiming(target, { duration: reduced ? 0 : 220, easing: EASE_OUT }); }, [target, reduced, on]);
  const off = p.line2;
  const lit = p.acc;
  const { thumb: size, stretch, travel } = large ? TOGGLE_LARGE : TOGGLE;
  const track = useAnimatedStyle(() => ({ backgroundColor: interpolateColor(on.value, [0, 1], [off, lit]) }));
  const thumb = useAnimatedStyle(() => ({ width: size + stretch * press.value, transform: [{ translateX: on.value * (travel - stretch * press.value) }] }));
  const glow = useAnimatedStyle(() => ({ opacity: on.value }));
  return (
    <Pressable accessibilityRole="switch" accessibilityLabel={label} accessibilityState={{ checked: mixed ? 'mixed' : value, disabled: !!disabled }} disabled={disabled}
      hitSlop={large ? 8 : 10} onPress={() => { haptic.selection(); onChange(!value); }}
      onPressIn={() => { if (!reduced) press.value = withTiming(1, { duration: 160, easing: EASE_OUT }); }}
      onPressOut={() => { press.value = withTiming(0, { duration: reduced ? 0 : 160, easing: EASE_OUT }); }}>
      <View style={[large ? styles.togBoxLarge : styles.togBox, disabled && styles.disabled]}>
        {large ? null : <Animated.View style={[styles.togGlow, { backgroundColor: p.accA(0.18), shadowColor: p.acc }, glow]} />}
        <Animated.View style={[large ? styles.togLarge : styles.tog, track]}>
          <Animated.View style={[large ? styles.thumbLarge : styles.thumb, thumb]} />
        </Animated.View>
      </View>
    </Pressable>
  );
}
const TOGGLE = { thumb: 18, stretch: 5, travel: 18 };
const TOGGLE_LARGE = { thumb: 27, stretch: 6, travel: 20 };

/** O giro de 12 pt do mock (fio com a ponta acesa); parado com movimento reduzido. */
export function Spinner({ size = 12 }: { size?: number }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const turn = useSharedValue(0);
  useEffect(() => {
    if (reduced) return;
    turn.value = withRepeat(withTiming(360, { duration: 600, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(turn);
  }, [reduced, turn]);
  const anim = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  return <Animated.View style={[{ width: size, height: size, borderRadius: size / 2, borderWidth: 1.5, borderColor: p.line2, borderTopColor: p.sub }, anim]} />;
}

/** Texto com brilho enquanto a rodada lê: a cor vai e volta entre o apagado e o forte; parado com movimento reduzido. */
export function Shimmer({ text, style }: { text: string; style?: StyleProp<object> }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const v = useSharedValue(0);
  useEffect(() => {
    if (reduced) return;
    v.value = withRepeat(withTiming(1, { duration: 700, easing: Easing.linear }), -1, true);
    return () => cancelAnimation(v);
  }, [reduced, v]);
  const sub = p.sub;
  const ink = p.ink;
  const anim = useAnimatedStyle(() => ({ color: interpolateColor(v.value, [0, 1], [sub, ink]) }));
  return <Animated.Text style={[style, anim]} numberOfLines={1}>{text}</Animated.Text>;
}

export type SaveState = 'idle' | 'saving' | 'saved' | 'error';
/** Salvando… → ✓ Salvo → Salvo automaticamente: o giro vira o check. */
export function SavedIndicator({ state, text }: { state: SaveState; text: string }) {
  const p = usePalette();
  const spin = useSharedValue(state === 'saving' ? 1 : 0);
  const check = useSharedValue(state === 'saving' || state === 'error' ? 0 : 1);
  useEffect(() => {
    spin.value = withTiming(state === 'saving' ? 1 : 0, { duration: 200, easing: EASE_OUT });
    check.value = withTiming(state === 'saving' || state === 'error' ? 0 : 1, { duration: 200, easing: EASE_OUT });
  }, [state, spin, check]);
  const spinStyle = useAnimatedStyle(() => ({ opacity: spin.value, transform: [{ scale: 0.25 + 0.75 * spin.value }] }));
  const checkStyle = useAnimatedStyle(() => ({ opacity: check.value, transform: [{ scale: 0.25 + 0.75 * check.value }] }));
  const error = state === 'error';
  return (
    <View style={styles.saved} accessibilityLiveRegion="polite" accessibilityRole={error ? 'alert' : undefined}>
      {error ? null : <View style={styles.savedIcon}>
        <Animated.View style={[StyleSheet.absoluteFill, spinStyle]}><Spinner size={12} /></Animated.View>
        <Animated.View style={[StyleSheet.absoluteFill, checkStyle]}><Icon name="Check" size={12} color={p.ok} /></Animated.View>
      </View>}
      <Text style={[styles.under, { color: error ? p.danger : p.ter }]}>{text}</Text>
    </View>
  );
}

/** O que abre e fecha: altura natural, só a opacidade anima. Altura medida prendia o conteúdo em zero quando a medida não vinha. */
export function Collapse({ open, children, style }: { open: boolean; children: ReactNode; style?: StyleProp<ViewStyle> }) {
  const reduced = useReducedMotion();
  const v = useSharedValue(open ? 1 : 0);
  const [mounted, setMounted] = useState(open);
  useEffect(() => {
    if (open) setMounted(true);
    v.value = withTiming(open ? 1 : 0, { duration: reduced ? 0 : 250, easing: EASE_IO });
    if (open) return;
    const t = setTimeout(() => setMounted(false), reduced ? 0 : 260);
    return () => clearTimeout(t);
  }, [open, reduced, v]);
  const anim = useAnimatedStyle(() => ({ opacity: v.value }));
  if (!open && !mounted) return null;
  return <Animated.View style={[style, anim]}>{children}</Animated.View>;
}

/** O `details` do mock: a seta gira e o conteúdo aparece embaixo. */
export function Disclosure({ title, initial = false, children }: { title: string; initial?: boolean; children: ReactNode }) {
  const p = usePalette();
  const [open, setOpen] = useState(initial);
  return (
    <View style={[styles.details, { borderTopColor: p.line }]}>
      <Pressable onPress={() => { haptic.selection(); setOpen((v) => !v); }} accessibilityRole="button" accessibilityState={{ expanded: open }}
        accessibilityLabel={title} hitSlop={8} style={styles.summary}>
        <DisclosureChevron open={open} color={p.sub} />
        <Text style={[styles.summaryText, { color: p.sub }]}>{title}</Text>
      </Pressable>
      {open ? <Animated.View>{children}</Animated.View> : null}
    </View>
  );
}

/**
 * "Segure para apagar": a faixa enche em 1,2 s e só então apaga; soltar antes desfaz. Leitor de tela: ativar chama
 * `onConfirm` quando há (pergunta antes, porque segurar não é gesto de quem usa o leitor), senão apaga. `wide` é a
 * faixa larga da página Memória, já na cor de perigo e com vibração ao concluir.
 */
export function HoldButton({ label, a11yLabel, onDone, onConfirm, disabled, wide }: {
  label: string; a11yLabel?: string; onDone: () => void; onConfirm?: () => void; disabled?: boolean; wide?: boolean;
}) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const fill = useSharedValue(0);
  const press = useSharedValue(0);
  const fillStyle = useAnimatedStyle(() => (reduced ? { width: '100%', opacity: fill.value } : { width: `${fill.value * 100}%`, opacity: 1 }));
  const sub = wide ? p.danger : p.sub;
  const hot = p.danger;
  const box = useAnimatedStyle(() => ({ transform: [{ scale: 1 - 0.03 * press.value }] }));
  const ink = useAnimatedStyle(() => ({ color: interpolateColor(press.value, [0, 1], [sub, hot]) }));
  const release = () => {
    fill.value = withTiming(0, { duration: 200, easing: EASE_OUT });
    press.value = withTiming(0, { duration: reduced ? 0 : 160, easing: EASE_OUT });
  };
  return (
    <Pressable disabled={disabled} delayLongPress={HOLD_MS} accessibilityRole="button" accessibilityLabel={a11yLabel ?? label}
      accessibilityActions={[{ name: 'activate', label }]}
      onAccessibilityAction={(e) => { if (e.nativeEvent.actionName === 'activate') (onConfirm ?? onDone)(); }}
      onPressIn={() => {
        fill.value = withTiming(1, { duration: HOLD_MS, easing: Easing.linear });
        press.value = withTiming(1, { duration: reduced ? 0 : wide ? 150 : 160, easing: EASE_OUT });
      }}
      onPressOut={release} onLongPress={() => { release(); if (wide) haptic.success(); onDone(); }}>
      <Animated.View style={[wide ? [styles.holdWide, { backgroundColor: p.s1 }, disabled && styles.disabled] : [styles.hold, { borderColor: p.line2 }], box]}>
        <Animated.View style={[styles.holdFill, { backgroundColor: withAlpha(p.danger, wide ? 0.25 : 0.28) }, fillStyle]} />
        <Animated.Text style={[wide ? styles.holdWideText : styles.holdText, ink]}>{label}</Animated.Text>
      </Animated.View>
    </Pressable>
  );
}
export const HOLD_MS = 1200;

/** Cartão de seção do mock: quadradinho do ícone no destaque, título, linha que explica e a peça da direita. */
export function PageCard({ icon, title, subtitle, right, below, children, onLayout }: {
  icon: IconName; title: string; subtitle?: ReactNode; right?: ReactNode; below?: ReactNode; children: ReactNode;
  onLayout?: (e: LayoutChangeEvent) => void;
}) {
  const p = usePalette();
  return (
    <View onLayout={onLayout} style={[styles.card, { backgroundColor: p.s1, borderColor: p.line }]}>
      <View style={styles.cardHead}>
        <View style={[styles.ico, { backgroundColor: p.accA(0.12), borderColor: p.accA(0.22) }]}><Icon name={icon} size={16} color={p.acc2} /></View>
        <View style={styles.cardTexts}>
          <Text style={[styles.h3, { color: p.ink }]} accessibilityRole="header">{title}</Text>
          {subtitle ? <Text style={[styles.cardSub, { color: p.sub }]}>{subtitle}</Text> : null}
        </View>
        {right}
      </View>
      {below}
      <View style={styles.cardBody}>{children}</View>
    </View>
  );
}

/** Número que conta até o valor (700 ms, saída cúbica), a ~20 quadros por segundo; movimento reduzido mostra direto. */
export function useCountUp(target: number, run: boolean) {
  const reduced = useReducedMotion();
  const [shown, setShown] = useState(run && !reduced ? 0 : target);
  const from = useRef(run && !reduced ? 0 : target);
  useEffect(() => {
    if (!run || reduced) { from.current = target; setShown(target); return; }
    const start = from.current;
    const t0 = Date.now();
    const id = setInterval(() => {
      const k = Math.min(1, (Date.now() - t0) / 700);
      const value = start + (target - start) * (1 - (1 - k) ** 3);
      setShown(value);
      if (k >= 1) { clearInterval(id); from.current = target; }
    }, 50);
    return () => clearInterval(id);
  }, [target, run, reduced]);
  return shown;
}

/** As sete barrinhas da semana, crescendo uma depois da outra; a de hoje no destaque claro. */
export function Spark({ bars, ready }: { bars: readonly number[]; ready: boolean }) {
  return <View style={styles.spark} accessible={false} importantForAccessibility="no-hide-descendants">
    {bars.map((v, i) => <SparkBar key={i} value={v} index={i} last={i === bars.length - 1} ready={ready} />)}
  </View>;
}
function SparkBar({ value, index, last, ready }: { value: number; index: number; last: boolean; ready: boolean }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const grow = useSharedValue(ready && reduced ? 1 : 0);
  useEffect(() => {
    if (!ready) return;
    grow.value = reduced ? withTiming(1, { duration: 500 }) : withDelay(index * 40, withTiming(1, { duration: 500, easing: EASE_OUT }));
  }, [ready, reduced, index, grow]);
  const anim = useAnimatedStyle(() => (reduced
    ? { height: SPARK_H * value, opacity: 0.4 + 0.6 * grow.value }
    : { height: SPARK_H * value * (0.15 + 0.85 * grow.value), opacity: 0.4 + 0.6 * grow.value }));
  return <View style={styles.slot}><Animated.View style={[styles.bar, { backgroundColor: last ? p.acc2 : p.accA(0.55) }, anim]} /></View>;
}
const SPARK_H = 34;

/** Faixa de logos que corre devagar e para com o dedo em cima; parada fora da tela e com movimento reduzido. */
export function Marquee({ children, running, fade }: { children: ReactNode; running: boolean; fade: ReactNode }) {
  const reduced = useReducedMotion();
  const [width, setWidth] = useState(0);
  const [held, setHeld] = useState(false);
  const p = useSharedValue(0);
  useEffect(() => {
    if (!running || reduced || held || !width) { cancelAnimation(p); return; }
    const start = p.value % 1;
    p.value = start;
    p.value = withRepeat(withTiming(start + 1, { duration: 40000, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(p);
  }, [running, reduced, held, width, p]);
  const anim = useAnimatedStyle(() => ({ transform: [{ translateX: -(p.value % 1) * width }] }));
  return (
    <Pressable onPressIn={() => setHeld(true)} onPressOut={() => setHeld(false)} accessible={false} importantForAccessibility="no-hide-descendants"
      style={styles.marquee}>
      <Animated.View style={[styles.track, anim]}>
        <View style={styles.trackCopy} onLayout={(e: LayoutChangeEvent) => setWidth(e.nativeEvent.layout.width)}>{children}</View>
        <View style={styles.trackCopy}>{children}</View>
      </Animated.View>
      {fade}
    </Pressable>
  );
}

/** O anel que pulsa em volta da marca enquanto ele está ligado. */
export function PingRing({ active }: { active: boolean }) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const v = useSharedValue(0);
  useEffect(() => {
    if (!active || reduced) { cancelAnimation(v); v.value = 0; return; }
    v.value = 0;
    v.value = withRepeat(withTiming(1, { duration: 2800, easing: Easing.bezier(0.2, 0, 0, 1) }), -1, false);
    return () => cancelAnimation(v);
  }, [active, reduced, v]);
  const anim = useAnimatedStyle(() => {
    const k = Math.min(1, v.value / 0.8);
    return { opacity: active && !reduced ? 0.7 * (1 - k) : 0, transform: [{ scale: 0.92 + 0.2 * k }] };
  });
  return <Animated.View pointerEvents="none" style={[styles.ring, { borderColor: p.accA(0.45) }, anim]} />;
}

const styles = StyleSheet.create((theme) => ({
  btn: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 36, paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.sm, borderWidth: 1 },
  btnText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  btnWrap: { paddingVertical: theme.base.space[1.5] },
  btnTextWrap: { flexShrink: 1 },
  togBox: { width: 42, height: 24 },
  togBoxLarge: { width: 51, height: 31 },
  togGlow: { position: 'absolute', top: -3, left: -3, right: -3, bottom: -3, borderRadius: theme.base.radius.full,
    shadowOpacity: 0.55, shadowRadius: 7, shadowOffset: { width: 0, height: 0 } },
  tog: { width: 42, height: 24, borderRadius: theme.base.radius.full },
  thumb: { position: 'absolute', top: 3, left: 3, height: 18, borderRadius: theme.base.radius.full, backgroundColor: '#ffffff' },
  togLarge: { width: 51, height: 31, borderRadius: theme.base.radius.full },
  thumbLarge: { position: 'absolute', top: 2, left: 2, height: 27, borderRadius: theme.base.radius.full, backgroundColor: '#ffffff',
    shadowColor: '#000000', shadowOpacity: 0.3, shadowRadius: 2, shadowOffset: { width: 0, height: 2 } },
  disabled: { opacity: 0.45 },
  saved: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  savedIcon: { width: 12, height: 12 },
  under: { fontSize: theme.base.text.xxs },
  details: { marginTop: theme.base.space[3], borderTopWidth: 1, paddingTop: theme.base.space[3] },
  summary: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 32 },
  summaryText: { flex: 1, fontSize: theme.base.text.xs },
  hold: { overflow: 'hidden', borderRadius: theme.base.radius.full, borderWidth: 1, paddingHorizontal: theme.base.space[3],
    minHeight: 32, justifyContent: 'center' },
  holdFill: { position: 'absolute', top: 0, bottom: 0, left: 0 },
  holdText: { fontSize: theme.base.text.xs },
  holdWide: { overflow: 'hidden', borderRadius: theme.base.radius.md, minHeight: 48, alignItems: 'center', justifyContent: 'center' },
  holdWideText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  card: { borderRadius: theme.base.radius.lg, borderWidth: 1,
    shadowColor: '#000', shadowOpacity: 0.35, shadowRadius: 12, shadowOffset: { width: 0, height: 8 } },
  cardHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingTop: theme.base.space[5], paddingHorizontal: theme.base.space[5] },
  ico: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  cardTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  h3: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  cardSub: { fontSize: theme.base.text.xs, lineHeight: 18 },
  cardBody: { paddingTop: theme.base.space[4], paddingHorizontal: theme.base.space[5], paddingBottom: theme.base.space[5] },
  spark: { flexDirection: 'row', alignItems: 'flex-end', height: 34 },
  // Vaga de 8 com barra de 5: o vão de 3 do mock.
  slot: { width: 8, alignItems: 'center' },
  bar: { width: 5, borderRadius: theme.base.radius.full },
  marquee: { overflow: 'hidden', marginHorizontal: -theme.base.space[5], marginBottom: theme.base.space[3], paddingVertical: theme.base.space[1] },
  track: { flexDirection: 'row' },
  trackCopy: { flexDirection: 'row', gap: theme.base.space[2], paddingRight: theme.base.space[2] },
  ring: { position: 'absolute', top: -6, left: -6, right: -6, bottom: -6, borderRadius: theme.base.radius.xl, borderWidth: 1.5 },
}));
