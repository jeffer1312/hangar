import { Children, isValidElement, type ReactElement, type ReactNode } from 'react';
import { Pressable, ScrollView, Text, TextInput, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, {
  useAnimatedStyle, useReducedMotion, useSharedValue, withTiming,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { HoldButton, Tap, Toggle, usePalette } from '../assistant/AssistantPageParts';
import { withAlpha } from '../config/colors';
import type { TagToneName } from './memoryPageModel';

// Peças da página Memória no celular, nas medidas do mock aprovado (aprovado-celular.html, opção B) e nas cores do tema.

/** Bloco da página: rótulo pequeno em cima, com contador ou link à direita. */
export function Section({ title, right, children, style, onLayout }: {
  title: string; right?: ReactNode; children: ReactNode; style?: StyleProp<ViewStyle>;
  onLayout?: (y: number) => void;
}) {
  const p = usePalette();
  return (
    <View style={style} onLayout={onLayout ? (e) => onLayout(e.nativeEvent.layout.y) : undefined}>
      <View style={styles.sh}>
        <Text style={[styles.shText, { color: p.sub }]} accessibilityRole="header">{title}</Text>
        {right}
      </View>
      {children}
    </View>
  );
}

/** Link do cabeçalho do bloco (Esconder, Ver tudo). */
export function SectionLink({ label, onPress }: { label: string; onPress: () => void }) {
  const p = usePalette();
  return (
    <Pressable onPress={() => { haptic.selection(); onPress(); }} hitSlop={14} accessibilityRole="button" accessibilityLabel={label}>
      <Text style={[styles.shText, { color: p.acc2 }]}>{label}</Text>
    </Pressable>
  );
}

export function SectionCount({ text }: { text: string }) {
  const p = usePalette();
  return <Text style={[styles.shText, { color: p.ter }]}>{text}</Text>;
}

/** Grupo de linhas num fundo só, com a divisória recuada até o texto entre elas. */
export function Group({ children, style }: { children: ReactNode; style?: StyleProp<ViewStyle> }) {
  const p = usePalette();
  const items = Children.toArray(children).filter(isValidElement) as ReactElement[];
  return (
    <View style={[styles.grp, { backgroundColor: p.s1 }, style]}>
      {items.map((child, i) => (
        <View key={child.key ?? i}>
          {i > 0 ? <View style={[styles.divider, { backgroundColor: p.line }]} /> : null}
          {child}
        </View>
      ))}
    </View>
  );
}

/** Cor da marca do Claude: logo de marca fica na cor dela; o resto da tela segue o tema. */
export const CLAUDE_BRAND = '#d97757';

/** Quadradinho do ícone da linha; `accent` no destaque, como o dos lugares. Aceita ícone ou letras (logo de texto). */
export function RowIcon({ icon, glyph, accent, color: brand }: { icon?: IconName; glyph?: string; accent?: boolean; color?: string }) {
  const p = usePalette();
  const color = brand ?? (accent ? p.acc2 : p.sub);
  return (
    <View style={[styles.ri, { backgroundColor: accent ? p.accA(0.16) : p.s3 }]}>
      {icon ? <Icon name={icon} size={16} color={color} /> : <Text style={[styles.glyph, { color }]}>{glyph}</Text>}
    </View>
  );
}

/** Linha do mock: ícone, título e descrição, peça da direita e seta quando abre algo. */
export function Row({ icon, glyph, accent, iconColor, leading, title, description, right, chevron, onPress, disabled, below, alignTop, label }: {
  icon?: IconName; glyph?: string; accent?: boolean; iconColor?: string; leading?: ReactNode; title: ReactNode; description?: ReactNode; right?: ReactNode;
  chevron?: boolean; onPress?: () => void; disabled?: boolean; below?: ReactNode; alignTop?: boolean; label?: string;
}) {
  const p = usePalette();
  const body = (
    <>
      <View style={[styles.row, alignTop && styles.rowTop]}>
        {leading ?? (icon || glyph ? <RowIcon icon={icon} glyph={glyph} accent={accent} color={iconColor} /> : null)}
        <View style={styles.rb}>
          {typeof title === 'string' ? <Text style={[styles.rt, { color: p.ink }]}>{title}</Text> : title}
          {description ? typeof description === 'string'
            ? <Text style={[styles.rd, { color: p.sub }]}>{description}</Text> : description : null}
        </View>
        {right}
        {chevron ? <Icon name="ChevronRight" size={17} color={p.ter} /> : null}
      </View>
      {below}
    </>
  );
  if (!onPress) return <View accessible={!!label} accessibilityLabel={label}>{body}</View>;
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label ?? (typeof title === 'string' ? title : undefined)}
      accessibilityState={{ disabled: !!disabled }} style={({ pressed }) => [pressed && { backgroundColor: p.s2 }, disabled && styles.disabled]}>
      {body}
    </Pressable>
  );
}

/** O número do passo de "Como funciona". */
export function StepNumber({ n }: { n: number }) {
  const p = usePalette();
  return <View style={[styles.num, { backgroundColor: p.accA(0.18) }]}><Text style={[styles.numText, { color: p.acc2 }]}>{n}</Text></View>;
}

/** Valor à direita da linha, em números de mesma largura. */
export function Value({ text, tone }: { text: string; tone?: 'ok' | 'warn' | 'link' }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const color = tone === 'ok' ? p.ok : tone === 'warn' ? theme.tokens.status.warning : tone === 'link' ? p.acc2 : p.sub;
  return <Text style={[tone ? styles.rvSmall : styles.rv, { color }]} numberOfLines={1}>{text}</Text>;
}

export function Badge({ n }: { n: number }) {
  const p = usePalette();
  return <View style={[styles.badge, { backgroundColor: p.acc }]}><Text style={[styles.badgeText, { color: p.onAcc }]}>{n}</Text></View>;
}

/** Linha centralizada de ação no fim do grupo (Mostrar todos). */
export function LinkRow({ label, onPress }: { label: string; onPress: () => void }) {
  const p = usePalette();
  return (
    <Pressable onPress={() => { haptic.selection(); onPress(); }} accessibilityRole="button" accessibilityLabel={label}
      style={({ pressed }) => [styles.linkRow, pressed && { backgroundColor: p.s2 }]}>
      <Text style={[styles.rt, { color: p.acc2 }]}>{label}</Text>
    </Pressable>
  );
}

/** Botão largo do topo e das folhas; `primary` no destaque. Encolhe ao apertar. */
export function Pill({ label, onPress, primary, disabled }: { label: string; onPress: () => void; primary?: boolean; disabled?: boolean }) {
  const p = usePalette();
  return (
    <View style={styles.pillCell}>
      <Tap onPress={onPress} disabled={disabled} label={label} scale={0.96}
        style={[styles.pill, { backgroundColor: primary ? p.acc : p.s3 }, disabled && styles.disabled]}>
        <Text style={[styles.pillText, { color: primary ? p.onAcc : p.ink }]} numberOfLines={1}>{label}</Text>
      </Tap>
    </View>
  );
}

/**
 * Segmentado do mock (ordem das notas): trilho no fundo e a escolhida mais clara, com sombra. `compact` é o Chave | Conta
 * de dentro da linha; `value` `null` deixa nenhum aceso (os escolhidos estão de jeitos diferentes).
 */
export function Seg<T extends string>({ options, value, onChange, label, compact, disabled }: {
  options: ReadonlyArray<{ v: T; label: string }>; value: T | null; onChange: (v: T) => void; label: string; compact?: boolean; disabled?: boolean;
}) {
  const p = usePalette();
  const reduced = useReducedMotion();
  return (
    <View style={[compact ? [styles.mini, { backgroundColor: p.canvas, borderColor: p.line }] : [styles.seg, { backgroundColor: p.s2 }],
      disabled && styles.disabled]} accessibilityRole="radiogroup" accessibilityLabel={label}>
      {options.map((o) => {
        const on = o.v === value;
        return (
          <Pressable key={o.v} onPress={() => { if (!on) { haptic.selection(); onChange(o.v); } }} disabled={disabled} accessibilityRole="radio"
            accessibilityLabel={o.label} accessibilityState={{ checked: on, selected: on, disabled: !!disabled }}
            hitSlop={compact ? { top: 8, bottom: 8, left: 2, right: 2 } : undefined}
            style={({ pressed }) => [compact ? [styles.miniBtn, on && { backgroundColor: p.s3, borderColor: p.line2 }]
              : [styles.segBtn, on && [styles.segOn, { backgroundColor: p.s3 }]], pressed && !on && !reduced && styles.segPressed]}>
            <Text style={[styles.segText, { color: on ? p.ink : p.sub }]} numberOfLines={1}>{o.label}</Text>
          </Pressable>
        );
      })}
    </View>
  );
}

/** Campo de busca das listas da página: lupa e o texto, que se apaga pelo botão do próprio campo. */
export function SearchBox({ value, onChange, placeholder, style }: {
  value: string; onChange: (text: string) => void; placeholder: string; style?: StyleProp<ViewStyle>;
}) {
  const p = usePalette();
  return (
    <View style={[styles.search, { backgroundColor: p.s2 }, style]}>
      <Icon name="Search" size={16} color={p.ter} />
      <TextInput value={value} onChangeText={onChange} placeholder={placeholder} placeholderTextColor={p.ter}
        autoCapitalize="none" autoCorrect={false} clearButtonMode="while-editing" returnKeyType="search"
        accessibilityLabel={placeholder} style={[styles.searchInput, { color: p.ink }]} />
    </View>
  );
}

/** Fichas roláveis de filtro (tipo de nota); a escolhida em tinta cheia. */
export function Chips<T extends string>({ options, value, onChange, label }: {
  options: ReadonlyArray<{ v: T; label: string }>; value: T; onChange: (v: T) => void; label: string;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  return (
    <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.chips}
      accessibilityRole="radiogroup" accessibilityLabel={label}>
      {options.map((o) => {
        const on = o.v === value;
        return (
          <Pressable key={o.v} onPress={() => { if (!on) { haptic.selection(); onChange(o.v); } }} accessibilityRole="radio"
            accessibilityLabel={o.label} accessibilityState={{ selected: on }} hitSlop={6}
            style={[styles.chip, { backgroundColor: on ? p.ink : p.s2 }]}>
            <Text style={[styles.chipText, { color: on ? theme.tokens.text.inverse : p.sub }]}>{o.label}</Text>
          </Pressable>
        );
      })}
    </ScrollView>
  );
}

export type TagTone = TagToneName;
/** Etiqueta pequena (tipo da nota, Fixada, Rascunho), no matiz do tom sobre o fundo. */
export function Tag({ text, tone = 'plain' }: { text: string; tone?: TagTone }) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const hue = tone === 'accent' ? p.acc2 : tone === 'ok' ? p.ok : tone === 'warn' ? theme.tokens.status.warning : p.sub;
  const bg = tone === 'accent' ? p.accA(0.18) : tone === 'ok' ? withAlpha(p.ok, 0.16) : tone === 'warn' ? withAlpha(theme.tokens.status.warning, 0.16) : p.s3;
  return <View style={[styles.tag, { backgroundColor: bg }]}><Text style={[styles.tagText, { color: hue }]}>{text}</Text></View>;
}

/** "Segure para esquecer": a faixa larga; o leitor de tela chama `onConfirm`, que pergunta antes. */
export function HoldBar(props: { label: string; onDone: () => void; onConfirm: () => void; disabled?: boolean }) {
  return <HoldButton {...props} wide />;
}

/** Frase pequena embaixo do grupo. */
export function Foot({ children }: { children: ReactNode }) {
  const p = usePalette();
  return <Text style={[styles.foot, { color: p.ter }]}>{children}</Text>;
}

/** Texto do bloco que não tem o que mostrar: carregando, vazio ou erro, com o "Tentar de novo" quando cabe. */
export function StateRow({ text, error, onRetry, retryLabel }: { text: string; error?: boolean; onRetry?: () => void; retryLabel?: string }) {
  const p = usePalette();
  return (
    <Group>
      <View style={styles.row} accessibilityRole={error ? 'alert' : undefined}>
        <Text selectable style={[styles.rd, styles.rb, { color: error ? p.danger : p.sub }]}>{text}</Text>
      </View>
      {onRetry && retryLabel ? <LinkRow label={retryLabel} onPress={onRetry} /> : null}
    </Group>
  );
}

/** Bloco de escolha (Quem anota, Busca): encolhe ao apertar e acende com o fio do destaque quando escolhido. */
export function ChoiceTile({ title, description, icon, checked, disabled, onPress }: {
  title: string; description: string; icon?: ReactNode; checked: boolean; disabled?: boolean; onPress: () => void;
}) {
  const p = usePalette();
  const reduced = useReducedMotion();
  const s = useSharedValue(1);
  const anim = useAnimatedStyle(() => ({ transform: [{ scale: s.value }] }));
  // O bloco ocupa a altura da linha da grade, como no mock: o Pressable e o desenho crescem juntos.
  return (
    <Pressable style={styles.fill} disabled={disabled} accessibilityRole="radio" accessibilityLabel={`${title}. ${description}`}
      accessibilityState={{ checked, selected: checked, disabled: !!disabled }}
      onPress={() => { haptic.selection(); onPress(); }}
      onPressIn={() => { if (!reduced) s.value = withTiming(0.97, { duration: 90 }); }}
      onPressOut={() => { s.value = withTiming(1, { duration: reduced ? 0 : 160 }); }}>
      <Animated.View style={[styles.fill, styles.tile, { backgroundColor: checked ? p.accA(0.1) : p.s1, borderColor: checked ? p.acc : p.line },
        checked && styles.tileOn, disabled && styles.disabled, anim]}>
        {icon}
        <Text style={[styles.tileName, { color: p.ink }, !icon && styles.tileNameBare]}>{title}</Text>
        <Text style={[styles.tileDesc, { color: p.sub }]}>{description}</Text>
      </Animated.View>
    </Pressable>
  );
}

/** Grade de duas colunas dos blocos de escolha e dos números. */
export function Grid2({ children }: { children: ReactNode }) {
  const items = Children.toArray(children);
  return (
    <View style={styles.grid}>
      {items.map((child, i) => <View key={i} style={styles.cell}>{child}</View>)}
    </View>
  );
}

/** O interruptor do mock (51×31) da página. */
export function Switch(props: { value: boolean; onChange: (next: boolean) => void; label: string; disabled?: boolean }) {
  return <Toggle {...props} large />;
}

/** As sete barrinhas da semana (22 pt); a de hoje no destaque claro. */
export function WeekBars({ days }: { days: readonly number[] }) {
  const p = usePalette();
  const top = Math.max(1, ...days);
  return (
    <View style={styles.spark} accessible={false} importantForAccessibility="no-hide-descendants">
      {days.map((v, i) => (
        <View key={i} style={[styles.sparkBar, {
          height: `${Math.max(8, Math.round((v / top) * 100))}%`,
          backgroundColor: i === days.length - 1 ? p.acc2 : p.accA(0.55),
        }]} />
      ))}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  sh: { flexDirection: 'row', justifyContent: 'space-between', alignItems: 'center', marginHorizontal: theme.base.space[1], marginBottom: theme.base.space[1.5] },
  shText: { fontSize: theme.base.text.xs },
  grp: { borderRadius: theme.base.radius.md, overflow: 'hidden' },
  divider: { height: StyleSheet.hairlineWidth * 2, marginLeft: theme.base.space[10] + theme.base.space[3] + theme.base.space[0.5] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 48, paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3] },
  rowTop: { alignItems: 'flex-start' },
  ri: { width: 30, height: 30, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  glyph: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.bold },
  rb: { flex: 1, minWidth: 0 },
  rt: { fontSize: theme.base.text.sm },
  rd: { fontSize: theme.base.text.xs, marginTop: 1, lineHeight: 18 },
  rv: { fontSize: theme.base.text.sm, fontVariant: ['tabular-nums'], maxWidth: '45%' },
  rvSmall: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  num: { width: 24, height: 24, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', marginTop: 1 },
  numText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold },
  badge: { minWidth: 22, height: 22, paddingHorizontal: theme.base.space[1.5], borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  badgeText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.bold },
  linkRow: { minHeight: 48, alignItems: 'center', justifyContent: 'center', paddingVertical: theme.base.space[3] },
  foot: { fontSize: theme.base.text.xxs, lineHeight: 16, marginTop: theme.base.space[1.5], marginHorizontal: theme.base.space[1] },
  disabled: { opacity: 0.45 },
  pillCell: { flex: 1 },
  seg: { flexDirection: 'row', padding: theme.base.space[0.5], borderRadius: theme.base.radius.sm },
  segPressed: { transform: [{ scale: 0.96 }] },
  segBtn: { flex: 1, minHeight: 32, paddingHorizontal: theme.base.space[1], borderRadius: theme.base.radius.sm - 2, alignItems: 'center', justifyContent: 'center' },
  segOn: { shadowColor: '#000000', shadowOpacity: 0.4, shadowRadius: 3, shadowOffset: { width: 0, height: 1 } },
  segText: { fontSize: theme.base.text.xs },
  mini: { flexDirection: 'row', padding: theme.base.space[0.5], gap: theme.base.space[0.5], borderRadius: theme.base.radius.sm, borderWidth: 1 },
  miniBtn: { minHeight: 28, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm - 3, borderWidth: 1, borderColor: 'transparent',
    alignItems: 'center', justifyContent: 'center' },
  search: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], minHeight: 40 },
  searchInput: { flex: 1, fontSize: theme.base.text.sm, paddingVertical: theme.base.space[2] },
  chips: { gap: theme.base.space[1.5], paddingVertical: theme.base.space[1] },
  chip: { minHeight: 32, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, justifyContent: 'center' },
  chipText: { fontSize: theme.base.text.xs },
  tag: { paddingHorizontal: theme.base.space[1.5], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, alignSelf: 'flex-start' },
  tagText: { fontSize: theme.base.text.xxxs },
  pill: { minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], alignItems: 'center', justifyContent: 'center' },
  pillText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  tile: { borderRadius: theme.base.radius.md, borderWidth: 1, padding: theme.base.space[3], minHeight: 44 },
  tileOn: { borderWidth: 1.5 },
  tileName: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginTop: theme.base.space[1.5] },
  tileNameBare: { marginTop: 0 },
  tileDesc: { fontSize: theme.base.text.xxs, lineHeight: 16 },
  grid: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  cell: { flexBasis: '45%', flexGrow: 1 },
  fill: { flexGrow: 1 },
  spark: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[0.5] + 1, height: 22, marginTop: theme.base.space[1.5] },
  sparkBar: { width: 6, borderRadius: theme.base.space[0.5] },
}));
