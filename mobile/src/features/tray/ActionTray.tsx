import { Children, useEffect, useRef, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import Animated, { FadeInDown, FadeInLeft, FadeInRight, useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { INK, SPACE } from '../../theme/scale';
import { superficie } from '../../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon, type IconName } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { EASE_OUT as EASE, Tap, Toggle } from '../assistant/AssistantPageParts';

/** Marca do cabeçalho; os ícones das linhas centralizam embaixo dela e os textos partem da mesma coluna. */
export const TRAY_MARK = 36;
const TEXT_COLUMN = TRAY_MARK + SPACE[3];
const NAME = '\u0001';

/** Texto com o nome em destaque no lugar em que o idioma o põe. */
function split(text: (slot: string) => string): [string, string] {
  const [before, after = ''] = text(NAME).split(NAME);
  return [before, after];
}

type PanelProps = {
  /** Muda a cada troca de conteúdo; `sub` diz se há para onde voltar. */
  page: string;
  sub: boolean;
  header: ReactNode;
  /** Um item por bloco: na abertura eles entram em sequência. */
  blocks: ReactNode;
  onClose: () => void;
  onBack: () => void;
};

/** O conteúdo da folha, sem ela: as animações de novidade desenham só isto. */
export function TrayPanel({ page, sub, header, blocks, onClose, onBack }: PanelProps) {
  const reduced = useReducedMotion();
  const { height } = useWindowDimensions();
  const first = useRef(page);
  const moved = useRef(false);
  if (page !== first.current) moved.current = true;
  const opening = !reduced && !moved.current;
  const entering = reduced || !moved.current ? undefined : (sub ? FadeInRight : FadeInLeft).duration(240).easing(EASE);
  return (
    <View>
      <Animated.View key={page} entering={entering}>
        <View style={styles.header}>{header}</View>
        {/* A folha tem a altura do conteúdo; em tela baixa ou texto ampliado, o que passa do teto rola. */}
        <ScrollView style={{ maxHeight: Math.round(height * 0.68) }} contentContainerStyle={styles.body} bounces={false} nestedScrollEnabled>
          {Children.toArray(blocks).map((block, i) => (
            <Animated.View key={(block as { key?: string }).key ?? i} entering={opening ? FadeInDown.duration(260).delay(60 + i * 28).easing(EASE) : undefined}>
              {block}
            </Animated.View>
          ))}
        </ScrollView>
      </Animated.View>
      <TrayClose sub={sub} onPress={sub ? onBack : onClose} />
    </View>
  );
}

export function ActionTray({ open, onDismissed, ...panel }: PanelProps & { open: boolean; onDismissed: () => void }) {
  // Cada abertura monta o conteúdo de novo: a entrada em sequência é da abertura, não da primeira vez.
  const openings = useRef(0);
  const wasOpen = useRef(false);
  if (open && !wasOpen.current) openings.current += 1;
  wasOpen.current = open;
  return <Sheet open={open} sizes={['auto']} onDismiss={onDismissed}><TrayPanel key={openings.current} {...panel} /></Sheet>;
}

// O × gira até virar voltar: é o mesmo botão, no mesmo lugar.
function TrayClose({ sub, onPress }: { sub: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const turn = useSharedValue(sub ? 1 : 0);
  useEffect(() => { turn.value = withTiming(sub ? 1 : 0, { duration: reduced ? 0 : 240, easing: EASE }); }, [sub, reduced, turn]);
  const close = useAnimatedStyle(() => ({ opacity: 1 - turn.value, transform: [{ rotate: `${-90 * turn.value}deg` }] }));
  const back = useAnimatedStyle(() => ({ opacity: turn.value, transform: [{ rotate: `${90 * (1 - turn.value)}deg` }] }));
  const color = theme.tokens.text.secondary;
  return (
    <View style={styles.close}>
      <Tap onPress={onPress} label={sub ? m.comum_voltar() : m.action_tray_close()} scale={0.9} hitSlop={8}
        style={[styles.closeDot, { backgroundColor: superficie(theme, 0.9) }]}>
        <Animated.View style={[styles.closeIcon, close]}><Icon name="X" size={14} color={color} /></Animated.View>
        <Animated.View style={[styles.closeIcon, back]}><Icon name="ChevronLeft" size={16} color={color} /></Animated.View>
      </Tap>
    </View>
  );
}

/** Cabeçalho do menu: a marca, o nome e uma linha com o estado. */
export function TrayHeader({ mark, name, dot, detail }: { mark: ReactNode; name: string; dot?: ReactNode; detail?: string }) {
  const { theme } = useUnistyles();
  return <>
    <View style={styles.mark}>{mark}</View>
    <View style={styles.headerText}>
      <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1} accessibilityRole="header">{name}</Text>
      {detail ? <View style={styles.detail}>
        {dot}
        <Text style={[styles.detailText, { color: theme.tokens.text.muted }]} numberOfLines={1}>{detail}</Text>
      </View> : null}
    </View>
  </>;
}

/** Cabeçalho das telas de dentro: só o título. */
export function TrayTitle({ children }: { children: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header" numberOfLines={2}>{children}</Text>;
}

export type TrayTile = { id: string; icon: IconName; label: string; a11y?: string; hint?: string; badge?: { n: number; label: string }; disabled?: boolean; onPress: () => void };

export function TrayTiles({ tiles }: { tiles: TrayTile[] }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.tiles}>
      {tiles.map((tile) => (
        <View key={tile.id} style={styles.tileSlot}>
          <Tap onPress={tile.onPress} disabled={tile.disabled} label={tile.badge ? `${tile.a11y ?? tile.label}, ${tile.badge.label}` : tile.a11y ?? tile.label} hint={tile.hint}
            style={[styles.tile, { backgroundColor: superficie(theme, 0.8) }, tile.disabled && styles.off]}>
            <View>
              <Icon name={tile.icon} size={19} color={theme.tokens.accent.base} />
              {tile.badge ? <View style={[styles.badge, { backgroundColor: theme.tokens.accent.base }]}>
                <Text style={styles.badgeText} maxFontSizeMultiplier={1}>{tile.badge.n}</Text>
              </View> : null}
            </View>
            <Text style={[styles.tileText, { color: theme.tokens.text.primary }]} numberOfLines={1}>{tile.label}</Text>
          </Tap>
        </View>
      ))}
    </View>
  );
}

function RowIcon({ name, color }: { name: IconName; color: string }) {
  return <View style={styles.rowIcon}><Icon name={name} size={19} color={color} /></View>;
}

export function TrayRow({ icon, label, sub, a11y, hint, chevron = true, destructive, disabled, onPress }: {
  icon: IconName; label: string; sub?: string; a11y?: string; hint?: string; chevron?: boolean; destructive?: boolean; disabled?: boolean; onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const color = destructive ? theme.tokens.status.error : theme.tokens.text.primary;
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={a11y ?? label} accessibilityHint={hint}
      accessibilityState={{ disabled: !!disabled }}
      style={({ pressed }) => [styles.row, sub ? styles.rowTall : null, pressed && styles.pressed, disabled && styles.off]}>
      <RowIcon name={icon} color={destructive ? color : theme.tokens.text.secondary} />
      <View style={styles.rowText}>
        <Text style={[styles.label, { color }]}>{label}</Text>
        {sub ? <Text style={[styles.sub, { color: theme.tokens.text.muted }]} numberOfLines={2}>{sub}</Text> : null}
      </View>
      {chevron && !destructive ? <View style={styles.chevron}><Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} /></View> : null}
    </Pressable>
  );
}

/** `spin`: o ícone dá uma volta ao ligar. */
export function TraySwitch({ icon, label, value, spin = false, onChange }: {
  icon: IconName; label: string; value: boolean; spin?: boolean; onChange: (next: boolean) => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const turn = useSharedValue(0);
  const icone = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  const change = (next: boolean) => {
    if (spin && next && !reduced) turn.value = withSequence(withTiming(0, { duration: 0 }), withTiming(360, { duration: 520, easing: EASE }));
    onChange(next);
  };
  return (
    <View style={styles.row}>
      <Animated.View style={icone}><RowIcon name={icon} color={spin && value ? theme.tokens.accent.base : theme.tokens.text.secondary} /></Animated.View>
      <Text style={[styles.label, styles.rowText, { color: theme.tokens.text.primary }]}>{label}</Text>
      <Toggle value={value} onChange={change} label={label} />
    </View>
  );
}

/** Lugar na lista com as duas setas: o número rola e a seta pula para o lado em que a sessão andou. */
export function TrayStepper({ icon, label, index, value, up, down }: {
  icon: IconName; label: string; index: number; value: (n: string) => string;
  up: { label: string; disabled: boolean; onPress: () => void }; down: { label: string; disabled: boolean; onPress: () => void };
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [before, after] = split(value);
  const text = [styles.count, { color: theme.tokens.text.muted }];
  const last = useRef(index);
  const rolls = useRef<'up' | 'down' | null>(null);
  if (last.current !== index) { rolls.current = index < last.current ? 'up' : 'down'; last.current = index; }
  const entering = reduced || !rolls.current ? undefined
    : FadeInDown.duration(220).easing(EASE).withInitialValues({ opacity: 0, transform: [{ translateY: rolls.current === 'up' ? -12 : 12 }] });
  return (
    <View style={styles.row}>
      <RowIcon name={icon} color={theme.tokens.text.secondary} />
      <Text style={[styles.label, styles.rowText, { color: theme.tokens.text.primary }]}>{label}</Text>
      <View style={styles.countBox} accessible accessibilityLabel={value(String(index))} accessibilityLiveRegion="polite">
        <Text style={text}>{before}</Text>
        <Animated.View key={index} entering={entering}><Text style={text}>{index}</Text></Animated.View>
        <Text style={text}>{after}</Text>
      </View>
      <View style={[styles.stepper, { backgroundColor: superficie(theme, 0.8) }]}>
        <StepArrow icon="ArrowUp" step={-1} {...up} />
        <View style={[styles.stepLine, { backgroundColor: theme.tokens.border.default }]} />
        <StepArrow icon="ArrowDown" step={1} {...down} />
      </View>
    </View>
  );
}

function StepArrow({ icon, step, label, disabled, onPress }: { icon: IconName; step: -1 | 1; label: string; disabled: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const y = useSharedValue(0);
  const nudge = useAnimatedStyle(() => ({ transform: [{ translateY: y.value }] }));
  return (
    <Pressable disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} hitSlop={{ top: 7, bottom: 7, left: step < 0 ? 7 : 0, right: step > 0 ? 7 : 0 }}
      onPress={() => {
        if (!reduced) y.value = withSequence(withTiming(step * 5, { duration: 70 }), withTiming(0, { duration: 240, easing: EASE }));
        onPress();
      }}
      style={({ pressed }) => [styles.step, pressed && styles.pressed, disabled && styles.off]}>
      <Animated.View style={nudge}><Icon name={icon} size={16} color={theme.tokens.text.primary} /></Animated.View>
    </Pressable>
  );
}

export function TrayDivider() {
  const { theme } = useUnistyles();
  return <View style={[styles.divider, { backgroundColor: theme.tokens.border.default }]} />;
}

export function TrayNote({ children }: { children: string }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.note, { color: theme.tokens.text.muted }]}>{children}</Text>;
}

/** Parágrafo com o nome da sessão em destaque. */
export function TrayText({ name, text }: { name: string; text: (slot: string) => string }) {
  const { theme } = useUnistyles();
  const [before, after] = split(text);
  return (
    <Text style={[styles.paragraph, { color: theme.tokens.text.secondary }]}>
      {before}<Text style={[styles.strong, { color: theme.tokens.text.primary }]}>{name}</Text>{after}
    </Text>
  );
}

export function TrayOption({ icon, label, sub, a11y, highlight, onPress }: { icon: IconName; label: string; sub?: string; a11y?: string; highlight?: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.optionSlot}>
      <Tap onPress={onPress} label={a11y ?? label} hint={sub} scale={0.98}
        style={[styles.option, { backgroundColor: highlight ? theme.tokens.accent.dim : superficie(theme, 0.8) }]}>
        <View style={styles.optionIcon}><Icon name={icon} size={20} color={theme.tokens.accent.base} /></View>
        <View style={styles.rowText}>
          <Text style={[styles.optionLabel, { color: theme.tokens.text.primary }]}>{label}</Text>
          {sub ? <Text style={[styles.sub, { color: theme.tokens.text.muted }]}>{sub}</Text> : null}
        </View>
      </Tap>
    </View>
  );
}

export type TrayButton = { id: string; label: string; destructive?: boolean; onPress: () => void };

/** Dois botões cabem lado a lado; com três os rótulos são longos e eles empilham. */
export function TrayButtons({ buttons }: { buttons: TrayButton[] }) {
  const { theme } = useUnistyles();
  const stacked = buttons.length > 2;
  return (
    <View style={[styles.buttons, stacked && styles.buttonsStacked]}>
      {buttons.map((b) => (
        <View key={b.id} style={stacked ? undefined : styles.tileSlot}>
          <Tap onPress={b.onPress} label={b.label} style={[styles.button, { backgroundColor: b.destructive ? theme.tokens.status.error : superficie(theme, 0.9) }]}>
            <Text style={[styles.buttonText, { color: b.destructive ? INK.onAccent : theme.tokens.text.primary }]}>{b.label}</Text>
          </Tap>
        </View>
      ))}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  header: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 40,
    marginTop: theme.base.space[2], marginBottom: theme.base.space[4], paddingLeft: theme.base.space[5], paddingRight: theme.base.space[5] + theme.base.space[10],
  },
  mark: { width: TRAY_MARK, alignItems: 'center' },
  headerText: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.base, lineHeight: 21, fontWeight: theme.base.weight.semibold },
  detail: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  detailText: { fontSize: theme.base.text.xs, lineHeight: 18, flexShrink: 1 },
  title: { flex: 1, fontSize: theme.base.text.lg, lineHeight: 24, fontWeight: theme.base.weight.semibold },
  close: { position: 'absolute', top: theme.base.space[2] + theme.base.space[1.5], right: theme.base.space[5] },
  closeDot: { width: 28, height: 28, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  closeIcon: { position: 'absolute' },
  body: { paddingHorizontal: theme.base.space[5], paddingBottom: theme.base.space[3] },
  tiles: { flexDirection: 'row', gap: theme.base.space[2], marginBottom: theme.base.space[2] },
  tileSlot: { flex: 1 },
  tile: { minHeight: 58, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[1] },
  tileText: { fontSize: theme.base.text.xxs, lineHeight: 15 },
  badge: { position: 'absolute', top: -4, left: 13, minWidth: 15, height: 15, borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[1], alignItems: 'center', justifyContent: 'center' },
  badgeText: { ...theme.type.badge, color: INK.onAccent },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 46 },
  rowTall: { minHeight: 54 },
  rowIcon: { width: TRAY_MARK, alignItems: 'center' },
  rowText: { flex: 1, minWidth: 0 },
  label: { fontSize: theme.base.text.sm, lineHeight: 20 },
  sub: { fontSize: theme.base.text.xxs, lineHeight: 16 },
  // O desenho da seta tem folga à direita: sem devolvê-la, ela para antes da borda dos outros controles.
  chevron: { marginRight: -5 },
  pressed: { opacity: 0.6 },
  off: { opacity: 0.42 },
  countBox: { flexDirection: 'row', overflow: 'hidden' },
  count: { fontSize: theme.base.text.xs, lineHeight: 20, fontVariant: ['tabular-nums'] },
  stepper: { flexDirection: 'row', borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  step: { width: 38, height: 32, alignItems: 'center', justifyContent: 'center' },
  stepLine: { width: StyleSheet.hairlineWidth },
  divider: { height: StyleSheet.hairlineWidth, marginLeft: TEXT_COLUMN, marginVertical: theme.base.space[1] },
  note: { fontSize: theme.base.text.xxs, lineHeight: 16, paddingLeft: TEXT_COLUMN, paddingVertical: theme.base.space[1] },
  paragraph: { fontSize: theme.base.text.sm, lineHeight: 21, marginBottom: theme.base.space[2] },
  strong: { fontWeight: theme.base.weight.semibold },
  optionSlot: { marginTop: theme.base.space[2] },
  option: { flexDirection: 'row', alignItems: 'center', minHeight: 62, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', paddingVertical: theme.base.space[2], paddingRight: theme.base.space[4] },
  optionIcon: { width: TEXT_COLUMN, alignItems: 'center' },
  optionLabel: { fontSize: theme.base.text.sm, lineHeight: 20, fontWeight: theme.base.weight.semibold },
  buttons: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  buttonsStacked: { flexDirection: 'column' },
  button: { minHeight: 46, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  buttonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, textAlign: 'center' },
}));
