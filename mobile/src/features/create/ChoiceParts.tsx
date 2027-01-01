import { createContext, useContext, useLayoutEffect, useState, type ReactNode, type Ref } from 'react';
import { Pressable, ScrollView, Text, TextInput, View, useWindowDimensions } from 'react-native';
import Animated, { FadeIn, useAnimatedStyle, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { tallSheetHeight } from '../../ui/sheetHeight';
import { useSettingsColors, withAlpha } from '../config/colors';
import { clamp, mix, OUT, SETTLE, useTo } from '../mainMachine/Stage';

// As peças das folhas de máquina, conta, pasta e onde trabalhar: título, cartão de escolha e cabeçalho das páginas internas.

export interface ChoiceShape {
  /** Página com lista própria ou campo em foco: a folha fica na altura grande e cede ao teclado. */
  tall: boolean;
  /** O brilho do topo, só na página do palco. */
  glow: boolean;
}
export const ChoiceShapeContext = createContext<(shape: ChoiceShape) => void>(() => {});

/** A página diz à folha como ela fica. */
export function useChoiceShape(tall: boolean, glow: boolean) {
  const shape = useContext(ChoiceShapeContext);
  useLayoutEffect(() => { shape({ tall, glow }); }, [shape, tall, glow]);
}

/** Cresce com o conteúdo até a altura grande e só então rola. */
export function ChoiceScroll({ ref, children }: { ref?: Ref<ScrollView>; children: ReactNode }) {
  const { height } = useWindowDimensions();
  return <ScrollView ref={ref} style={[styles.scroll, { maxHeight: tallSheetHeight(height) }]} nestedScrollEnabled alwaysBounceVertical={false} showsVerticalScrollIndicator={false}
    keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag">{children}</ScrollView>;
}

export function ChoiceTitle({ title, body }: { title: string; body: string }) {
  const still = useReducedMotion();
  return <View style={styles.heading}>
    <Text accessibilityRole="header" style={styles.title}>{title}</Text>
    <Animated.Text key={body} entering={still ? undefined : FadeIn.duration(250)} style={styles.subtitle}>{body}</Animated.Text>
  </View>;
}

export function ChoiceIcon({ icon, color }: { icon: IconName; color?: string }) {
  const { theme } = useUnistyles();
  return <View style={[styles.tile, { backgroundColor: color ? withAlpha(color, 0.14, theme.tokens.fillSubtle) : theme.tokens.fillSubtle }]}>
    <Icon name={icon} size={20} color={color ?? theme.tokens.text.secondary} />
  </View>;
}

/** Os cartões, com a margem da folha dos lados e o respiro do pé. */
export function ChoiceCards({ children }: { children: ReactNode }) {
  return <View style={styles.cards}>{children}</View>;
}

/** Um cartão de escolha. `more`: no lugar do rádio, a seta de quem abre outra página; `below`: o que o escolhido mostra embaixo. */
export function ChoiceCard({ on, more = false, label, hint, title, leading, tile, disabled = false, faded = false, below, onPress, children }: {
  on: boolean; more?: boolean; label: string; hint?: string; title: ReactNode; leading?: ReactNode; tile?: ReactNode; disabled?: boolean; faded?: boolean; below?: ReactNode; onPress: () => void; children?: ReactNode;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const mark = useTo(on ? 1 : 0, 300, 0, OUT, on ? 1 : 0);
  const marked = useAnimatedStyle(() => ({ opacity: mark.value }));
  return <View style={[styles.card, { borderColor: c.border, backgroundColor: theme.tokens.fillSubtle }, (disabled || faded) && styles.faded]}>
    <Animated.View pointerEvents="none" style={[styles.cardOn, { borderColor: theme.tokens.accent.base, backgroundColor: c.accentDim }, marked]} />
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole={more ? 'button' : 'radio'} accessibilityLabel={label} accessibilityHint={hint || undefined}
      accessibilityState={more ? { selected: on, disabled } : { selected: on, checked: on, disabled }} style={({ pressed }) => [styles.head, pressed && styles.pressed]}>
      {tile}
      <View style={styles.texts}>
        <View style={styles.nameLine}>{leading}<Text numberOfLines={1} style={styles.name}>{title}</Text></View>
        {children}
      </View>
      {more ? <Icon name="ChevronRight" size={17} color={theme.tokens.text.muted} /> : <Radio on={on} />}
    </Pressable>
    {below}
  </View>;
}

function Radio({ on }: { on: boolean }) {
  const { theme } = useUnistyles();
  const fill = useTo(on ? 1 : 0, on ? 450 : 200, 0, on ? SETTLE : OUT, on ? 1 : 0);
  const filled = useAnimatedStyle(() => ({ opacity: clamp(fill.value * 2), transform: [{ scale: mix(0.4, 1, fill.value) }] }));
  return <View style={styles.radio}>
    <Animated.View style={[styles.radioOn, filled]}><Icon name="Check" size={14} color={theme.ink.onAction} /></Animated.View>
  </View>;
}

/** A descrição do cartão, e o texto de quem escreve dentro dela. */
export const choiceText = StyleSheet.create((theme) => ({
  detail: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.text.secondary },
  note: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, fontWeight: theme.base.weight.normal },
  warn: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.status.warning },
  error: { fontSize: theme.base.text.sm, color: theme.tokens.status.error },
}));

/** O cabeçalho de uma página interna da folha. */
export function PageHead({ title, onBack }: { title: string; onBack: () => void }) {
  const { theme } = useUnistyles();
  return <Pressable onPress={onBack} accessibilityRole="button" accessibilityLabel={m.comum_voltar()} style={({ pressed }) => [styles.pageHead, pressed && styles.pressed]}>
    <Icon name="ChevronLeft" size={24} color={theme.tokens.accent.base} />
    <Text numberOfLines={1} style={styles.pageTitle}>{title}</Text>
  </Pressable>;
}

export function ChoiceSearch({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  const { theme } = useUnistyles();
  const [focused, setFocused] = useState(false);
  return <View style={[styles.search, focused && { borderColor: theme.tokens.accent.base }]}>
    <Icon name="Search" size={18} color={theme.tokens.text.muted} />
    <TextInput accessibilityLabel={label} placeholder={label} value={value} onChangeText={onChange} onFocus={() => setFocused(true)} onBlur={() => setFocused(false)}
      autoCapitalize="none" autoCorrect={false} returnKeyType="search" clearButtonMode="while-editing" style={styles.searchInput} placeholderTextColor={theme.tokens.text.muted} />
  </View>;
}

/** O trecho buscado fica destacado no nome. */
export function SearchMatch({ label, search }: { label: string; search: string }) {
  const { theme } = useUnistyles();
  const at = search ? label.toLowerCase().indexOf(search.toLowerCase()) : -1;
  if (at < 0) return label;
  return <>{label.slice(0, at)}<Text style={{ backgroundColor: withAlpha(theme.tokens.accent.base, 0.3) }}>{label.slice(at, at + search.length)}</Text>{label.slice(at + search.length)}</>;
}

/** Texto que se toca, com alvo inteiro: tentar de novo e o que abre outra página. */
export function LinkButton({ label, icon, quiet = false, onPress }: { label: string; icon?: IconName; quiet?: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const color = quiet ? theme.tokens.text.muted : theme.tokens.accent.base;
  return <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} style={({ pressed }) => [styles.link, quiet && styles.linkQuiet, pressed && styles.pressed]}>
    {icon ? <Icon name={icon} size={15} color={color} /> : null}
    <Text style={[styles.linkText, { color }]}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  scroll: { flexGrow: 0, flexShrink: 1 },
  heading: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.4, textAlign: 'center', color: theme.tokens.text.primary },
  subtitle: { marginTop: theme.base.space[1], fontSize: theme.base.text.sm, textAlign: 'center', color: theme.tokens.text.muted },
  tile: { width: 40, height: 40, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  cards: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[6] },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', marginBottom: theme.base.space[2] },
  cardOn: { position: 'absolute', top: -1, right: -1, bottom: -1, left: -1, borderWidth: 1.5, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  faded: { opacity: 0.5 },
  head: { minHeight: 64, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3], borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  pressed: { opacity: 0.6 },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  nameLine: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  radio: { width: 22, height: 22, borderRadius: theme.base.radius.full, borderWidth: 1.5, borderColor: theme.tokens.border.strong },
  radioOn: { position: 'absolute', top: -1.5, left: -1.5, width: 22, height: 22, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.accent.base, alignItems: 'center', justifyContent: 'center' },
  pageHead: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3] },
  pageTitle: { flex: 1, minWidth: 0, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  search: {
    minHeight: 46, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginHorizontal: theme.base.space[4], paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1.5, borderColor: 'transparent', backgroundColor: theme.tokens.fillSubtle,
  },
  searchInput: { flex: 1, minWidth: 0, minHeight: 44, fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  link: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  linkQuiet: { justifyContent: 'center' },
  linkText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
}));
