import { memo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { liveVoiceMinute, type LiveVoiceDone, type LiveVoiceUnfulfilled } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { superficie } from '../../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';

const DoneRow = memo(function DoneRow({ item, first }: { item: LiveVoiceDone; first: boolean }) {
  const { theme } = useUnistyles();
  return (
    <View style={[styles.row, !first && styles.line]}>
      <Icon name="CircleCheck" size={18} color={theme.tokens.status.success} />
      <View style={styles.body}>
        <Text style={styles.text}>{item.text}</Text>
        {item.asked ? <Text style={styles.detail} numberOfLines={3}>{m.live_voice_done_asked({ text: item.asked })}</Text> : null}
      </View>
      <Text style={styles.time}>{liveVoiceMinute(item.at)}</Text>
    </View>
  );
}, (a, b) => a.first === b.first && a.item.id === b.item.id && a.item.text === b.item.text && a.item.asked === b.item.asked && a.item.at === b.item.at);

/** O que a voz fez nesta chamada, do mais novo ao mais velho. */
export function VoiceDone({ items }: { items: LiveVoiceDone[] }) {
  return <View style={styles.card}>
    <Text accessibilityRole="header" style={styles.title}>{m.live_voice_done_title()}</Text>
    {items.map((item, i) => <DoneRow key={item.id} item={item} first={i === 0} />)}
  </View>;
}

/** A voz disse que fez e não fez. Sem `action`, só dá para dispensar o aviso. */
export function VoiceUnfulfilled({ item, onResolve }: { item: LiveVoiceUnfulfilled; onResolve: (id: number, run: boolean) => void }) {
  const { theme } = useUnistyles();
  const { action } = item;
  return <View style={[styles.card, styles.warn]} accessibilityLiveRegion="polite">
    <View style={styles.warnHead}>
      <Icon name="CircleAlert" size={18} color={theme.tokens.status.warning} />
      <Text accessibilityRole="alert" style={styles.warnTitle}>{m.live_voice_unfulfilled_title()}</Text>
    </View>
    <Text style={styles.text}>{item.text}</Text>
    <View style={styles.buttons}>
      {action ? <Pressable onPress={() => onResolve(item.id, true)} accessibilityRole="button" accessibilityLabel={action} style={[styles.button, styles.primary]}>
        <Text style={styles.primaryText}>{action}</Text>
      </Pressable> : null}
      <Pressable onPress={() => onResolve(item.id, false)} accessibilityRole="button" accessibilityLabel={item.dismiss} style={styles.button}>
        <Text style={styles.text}>{item.dismiss}</Text>
      </Pressable>
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous', backgroundColor: superficie(theme) },
  title: { ...theme.type.label, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary, marginBottom: theme.base.space[1] },
  row: { flexDirection: 'row', gap: theme.base.space[2], paddingVertical: theme.base.space[2] },
  line: { borderTopWidth: 1, borderColor: theme.tokens.border.subtle },
  body: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  text: { ...theme.type.label, fontWeight: theme.base.weight.normal, color: theme.tokens.text.primary },
  detail: { ...theme.type.meta, color: theme.tokens.text.muted },
  time: { ...theme.type.meta, color: theme.tokens.text.muted, fontVariant: ['tabular-nums'] },
  warn: { gap: theme.base.space[2], borderWidth: 1, borderColor: theme.tokens.status.warning },
  warnHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  warnTitle: { ...theme.type.label, fontWeight: theme.base.weight.bold, color: theme.tokens.status.warning },
  buttons: { flexDirection: 'row', gap: theme.base.space[2] },
  button: { flex: 1, minHeight: 44, paddingHorizontal: theme.base.space[3], alignItems: 'center', justifyContent: 'center',
    borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: theme.tokens.border.default },
  primary: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.base },
  primaryText: { ...theme.type.label, color: theme.ink.onAction },
}));
