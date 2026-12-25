import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { effortLabel } from '../features/pills/pills';
import { StopSlider } from '../ui/StopSlider';
import type { useEffortControl } from '../features/pills/effortControl';

export type EffortView = Pick<ReturnType<typeof useEffortControl>, 'items' | 'select'> &
  Partial<Pick<ReturnType<typeof useEffortControl>, 'hidden' | 'value' | 'loading' | 'applying' | 'error' | 'notice' | 'load'>>
  /** Volta ao nível padrão, que vira a primeira parada da barra. */
  & { clear?: () => void };

/** O raciocínio do modelo em uso, no pé do seletor. */
export function EffortSection({ effort }: { effort: EffortView }) {
  if (effort.hidden) return null;
  const levels = effort.items.map((it) => ({ id: it.id ?? it.label, label: it.label === 'xhigh' ? m.mobile_reasoning_extra() : effortLabel(it.label), selected: !!it.selected }));
  const { clear } = effort;
  const first = clear ? 1 : 0;
  const at = levels.findIndex((it) => it.selected);
  return <View style={styles.section}>
    {effort.loading ? <Skeleton rows={1} /> : effort.error ? <Failure text={effort.error} onRetry={() => void effort.load?.()} />
      : !levels.length ? <EffortHint text={m.native_picker_no_reasoning()} />
        : <StopSlider brain unset={!!clear} label={m.native_new_chat_reasoning()} stops={clear ? [{ id: '', label: m.criar_padrao() }, ...levels] : levels} index={at + first}
          disabled={effort.applying} onChange={(i) => (i < first ? clear?.() : effort.select(levels[i - first].id))} />}
    <Notice text={effort.notice} />
  </View>;
}

/** No lugar da barra, quando não há níveis a mostrar. */
export function EffortHint({ text }: { text: string }) { return <View style={styles.none}><Text style={styles.noneText}>{text}</Text></View>; }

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
  none: { minHeight: 54, justifyContent: 'center', paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.fillSubtle },
  noneText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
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
