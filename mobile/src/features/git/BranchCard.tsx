import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../ui/Icon';
import { SolidButton } from './SolidButton';
import * as m from '@hangar/core/src/paraglide/messages';

type Props = {
  branch: string | null; ahead: number | null; behind: number | null;
  // Falso quando a contagem falhou: sem os números, as duas ações ficam à mão.
  counted?: boolean;
  busy: boolean; disabled: boolean;
  onBranches: () => void; onPull: () => void; onSend: () => void; onFetch: () => void;
};

export function BranchCard({ branch, ahead, behind, counted = true, busy, disabled, onBranches, onPull, onSend, onFetch }: Props) {
  const { theme } = useUnistyles();
  const absent = counted && ahead === null && behind === null;
  const even = counted && !absent && !ahead && !behind;
  const name = branch ?? m.ctx_sem_branch();
  const link = (label: string, onPress: () => void) => <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled }} disabled={disabled} onPress={onPress}
    style={[styles.link, disabled && styles.disabled]}>
    <Text style={styles.linkText}>{label}</Text>
  </Pressable>;
  return <View style={styles.card}>
    <Pressable accessibilityRole="button" accessibilityLabel={m.mobile_git_open_branches({ branch: name })} onPress={onBranches} style={({ pressed }) => [styles.top, pressed && styles.pressed]}>
      <View style={styles.mark}><Icon name="GitBranch" size={18} color={theme.tokens.accent.base} /></View>
      <View style={styles.names}>
        <Text numberOfLines={1} ellipsizeMode="middle" style={styles.name}>{name}</Text>
        <Text numberOfLines={1} style={styles.hint}>{m.mobile_git_switch_hint()}</Text>
      </View>
      {busy ? <ActivityIndicator size="small" color={theme.tokens.text.muted} /> : <Icon name="ChevronRight" size={18} color={theme.tokens.text.muted} />}
    </Pressable>
    {branch === null ? null : even || absent ? <View style={styles.state}>
      <Icon name={even ? 'CircleCheck' : 'ArrowUp'} size={16} color={even ? theme.tokens.status.success : theme.tokens.text.muted} />
      <Text style={styles.stateText}>{even ? m.mobile_git_even() : m.mobile_git_absent()}</Text>
      {even ? link(m.mobile_git_fetch(), onFetch) : link(m.mobile_git_send(), onSend)}
    </View> : <View style={styles.sync}>
      {behind || !counted ? <SolidButton grow icon="ArrowDown" label={behind ? m.mobile_git_pull_n({ n: behind }) : m.mobile_git_pull()} disabled={disabled} onPress={onPull} /> : null}
      {ahead || !counted ? <SolidButton grow primary icon="ArrowUp" label={ahead ? m.mobile_git_send_n({ n: ahead }) : m.mobile_git_send()} disabled={disabled} onPress={onSend} /> : null}
    </View>}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { padding: theme.base.space[1], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', backgroundColor: theme.tokens.fillSubtle },
  top: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  pressed: { backgroundColor: theme.tokens.fillSubtle },
  mark: { width: 36, height: 36, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md, borderCurve: 'continuous', backgroundColor: theme.tokens.accent.dim },
  names: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  hint: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  sync: { flexDirection: 'row', gap: theme.base.space[2], padding: theme.base.space[2], paddingTop: theme.base.space[1] },
  state: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingLeft: theme.base.space[3] },
  stateText: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  link: { minHeight: 44, minWidth: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.accent.base },
  disabled: { opacity: 0.5 },
}));
