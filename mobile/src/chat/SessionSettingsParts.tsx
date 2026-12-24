import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { effortLabel } from '../features/pills/pills';
import type { useEffortControl } from '../features/pills/effortControl';

export type EffortView = Pick<ReturnType<typeof useEffortControl>, 'items' | 'select'> &
  Partial<Pick<ReturnType<typeof useEffortControl>, 'hidden' | 'value' | 'loading' | 'applying' | 'error' | 'notice' | 'load'>>
  /** Volta ao nível padrão: o toque no nível marcado o desmarca. */
  & { clear?: () => void };

/** O raciocínio do modelo em uso, no pé do seletor: um toque troca o nível. */
export function EffortSection({ effort, model }: { effort: EffortView; model: string }) {
  if (effort.hidden) return null;
  const known = effort.loading || !!effort.error || effort.items.length > 0;
  return <View style={styles.section}>
    {known ? <View style={styles.sectionHead}>
      <Text style={styles.sectionLabel} accessibilityRole="header">{m.native_new_chat_reasoning()}</Text>
      <Text style={styles.sectionValue} numberOfLines={1}>{model}</Text>
    </View> : null}
    {effort.loading ? <Skeleton rows={1} /> : effort.error ? <Failure text={effort.error} onRetry={() => void effort.load?.()} />
      : !effort.items.length ? <Text style={styles.none}>{m.native_picker_no_reasoning()}</Text>
        : <Segments disabled={effort.applying} onPick={(id) => void effort.select(id)} onClear={effort.clear}
          items={effort.items.map((it) => ({ id: it.id ?? it.label, label: it.label === 'xhigh' ? m.mobile_reasoning_extra() : effortLabel(it.label), selected: !!it.selected }))} />}
    <Notice text={effort.notice} />
  </View>;
}

const ONE_ROW = 6;
// Faixa de 40: o toque completa os 44.
const HIT = { top: 3, bottom: 3 };

/** Escolha única em faixa, numa linha só até seis opções. */
export function Segments({ items, disabled = false, onPick, onClear, label }: {
  items: { id: string; label: string; selected: boolean; disabled?: boolean; hint?: string }[]; disabled?: boolean; onPick: (id: string) => void;
  onClear?: () => void; label?: string;
}) {
  const { theme } = useUnistyles();
  return <View style={[styles.track, items.length > ONE_ROW && styles.wrap]} accessibilityRole="radiogroup" accessibilityLabel={label}>
    {items.map((it) => {
      const off = disabled || !!it.disabled;
      return <Pressable key={it.id} disabled={off} hitSlop={HIT} onPress={() => { if (!it.selected) onPick(it.id); else onClear?.(); }}
        style={({ pressed }) => [styles.segment, items.length > ONE_ROW && styles.third,
          { backgroundColor: it.selected ? theme.tokens.accent.base : pressed ? theme.tokens.fillSubtle : 'transparent' }, off && styles.off]}
        accessibilityRole="radio" accessibilityLabel={it.label} accessibilityHint={it.hint} accessibilityState={{ selected: it.selected, checked: it.selected, disabled: off }}>
        <Text style={[styles.segmentText, it.selected && styles.segmentOn]} numberOfLines={1} adjustsFontSizeToFit minimumFontScale={0.8}>{it.label}</Text>
      </Pressable>;
    })}
  </View>;
}

export function Title({ text }: { text: string }) { return <Text style={styles.title} numberOfLines={1} accessibilityRole="header">{text}</Text>; }
export function Separator() { return <View style={styles.separator} />; }
export function Skeleton({ rows }: { rows: number }) {
  return <View style={styles.skeleton} accessibilityLabel={m.native_ctl_loading()} accessibilityRole="progressbar">
    {Array.from({ length: rows }, (_, i) => <View key={i} style={styles.bone} />)}
  </View>;
}
export function Empty({ text }: { text: string }) { return <Text style={styles.empty}>{text}</Text>; }
export function Notice({ text }: { text?: string | null }) { return text ? <Text style={[styles.note, styles.danger]} accessibilityRole="alert">{text}</Text> : null; }
export function Failure({ text, onRetry }: { text: string; onRetry: () => void }) {
  return <View style={styles.failure}><Text style={[styles.note, styles.danger]}>{m.native_ctl_failed({ reason: text })}</Text>
    <SmallButton label={m.native_ctl_retry()} onPress={onRetry} /></View>;
}
export function Probe({ hint, onPress }: { hint: string; onPress: () => void }) {
  return <View style={styles.probe}><Text style={[styles.note, styles.grow]}>{hint}</Text><SmallButton label={m.native_ctl_probe()} onPress={onPress} /></View>;
}
function SmallButton({ label, onPress }: { label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  return <Pressable onPress={onPress} hitSlop={{ top: 6, bottom: 6 }} accessibilityRole="button"
    style={({ pressed }) => [styles.small, pressed && { backgroundColor: theme.tokens.fillSubtle }]}><Text style={styles.smallText}>{label}</Text></Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  section: { gap: theme.base.space[1.5] },
  sectionHead: { flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[2] },
  sectionLabel: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  sectionValue: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  none: { minHeight: 40, textAlignVertical: 'center', paddingVertical: theme.base.space[2], fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  track: { flexDirection: 'row', padding: theme.base.space[0.5], borderRadius: theme.base.radius.md, backgroundColor: theme.tokens.fillSubtle },
  wrap: { flexWrap: 'wrap' },
  segment: { flex: 1, minWidth: 0, minHeight: 40, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[0.5], borderRadius: theme.base.radius.sm },
  third: { flexGrow: 1, flexShrink: 1, flexBasis: '30%' },
  segmentText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  segmentOn: { fontWeight: theme.base.weight.semibold, color: theme.ink.onAccent },
  off: { opacity: 0.5 },
  title: { paddingHorizontal: theme.base.space[2], paddingTop: theme.base.space[1.5], paddingBottom: theme.base.space[1], fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.medium, letterSpacing: 0.4, textTransform: 'uppercase', color: theme.tokens.text.muted },
  separator: { height: 1, marginHorizontal: -4, marginVertical: theme.base.space[0.5], backgroundColor: theme.tokens.border.default },
  skeleton: { gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  bone: { height: 22, borderRadius: theme.base.radius.sm, backgroundColor: theme.tokens.fillSubtle },
  empty: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[4], fontSize: theme.base.text.xs, textAlign: 'center', color: theme.tokens.text.muted },
  note: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  danger: { color: theme.tokens.status.error },
  failure: { alignItems: 'flex-start', gap: theme.base.space[1.5], paddingVertical: theme.base.space[1] },
  probe: { flexDirection: 'row', alignItems: 'center', paddingVertical: theme.base.space[0.5] },
  grow: { flex: 1 },
  small: { minHeight: 28, justifyContent: 'center', marginHorizontal: theme.base.space[2], paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.default },
  smallText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, color: theme.tokens.accent.base },
}));
