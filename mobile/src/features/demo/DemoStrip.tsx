import { Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useSettingsColors } from '../config/colors';
import { superficie } from '../../theme/superficie';
import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';

/** Aviso no topo da lista; `onLeave` fecha a gaveta que a mostra. */
export function DemoStrip({ onLeave }: { onLeave?: () => void }) {
  const router = useRouter();
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <View style={[styles.strip, { backgroundColor: c.accentDim }]}>
    <Text style={[styles.stripText, { color: c.text }]}>{m.demo_strip()}</Text>
    <Pressable accessibilityRole="button" accessibilityLabel={m.install_title()} style={styles.install}
      onPress={() => { onLeave?.(); router.push('/install' as never); }}>
      <View style={[styles.pill, { backgroundColor: theme.tokens.accent.base }]}>
        <Text style={[styles.pillText, { color: theme.ink.onAccent }]}>{m.demo_install()}</Text>
      </View>
    </Pressable>
  </View>;
}

/** No trilho e nas abas do tablet só cabem os ícones. */
export function DemoIcons({ style }: { style: StyleProp<ViewStyle> }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  return <>
    <Pressable onPress={() => router.push('/install' as never)} style={style} accessibilityRole="button" accessibilityLabel={m.install_title()}>
      <Icon name="Download" size={20} color={theme.tokens.accent.base} />
    </Pressable>
    <Pressable onPress={() => router.push('/help' as never)} style={style} accessibilityRole="button" accessibilityLabel={m.help_title()}>
      <Icon name="CircleHelp" size={20} />
    </Pressable>
  </>;
}

/** Rodapé da lista. Não é sessão: sem contagem no título. */
export function HelpRow({ onLeave }: { onLeave?: () => void }) {
  const router = useRouter();
  const { theme } = useUnistyles();
  return <View style={styles.help}>
    <View style={styles.helpHeader}>
      <View style={[styles.dot, { backgroundColor: theme.tokens.status.success }]} />
      <Text accessibilityRole="header" style={styles.helpHeading}>{m.demo_start_here()}</Text>
    </View>
    <Pressable accessibilityRole="button" accessibilityLabel={`${m.help_title()}, ${m.help_row()}`}
      style={[styles.row, { backgroundColor: superficie(theme, 0.4) }]} onPress={() => { onLeave?.(); router.push('/help' as never); }}>
      <View style={styles.mark}><HangarMark size={22} color={theme.tokens.accent.base} /></View>
      <View style={styles.rowTexts}>
        <Text style={styles.rowTitle}>{m.help_title()}</Text>
        <Text style={styles.rowText}>{m.help_row()}</Text>
        <Text style={styles.rowMeta}>{m.help_scope()}</Text>
      </View>
    </Pressable>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  strip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 52, paddingLeft: theme.base.space[3], paddingRight: theme.base.space[2],
    borderRadius: theme.base.radius.lg, marginHorizontal: theme.base.space[1], marginBottom: theme.base.space[2] },
  stripText: { flex: 1, fontSize: theme.base.text.xs, lineHeight: 19 },
  install: { minWidth: 44, minHeight: 44, justifyContent: 'center' },
  pill: { minHeight: 36, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full },
  pillText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  help: { paddingBottom: theme.base.space[4] },
  helpHeader: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[1.5] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.xs },
  helpHeading: { flexShrink: 1, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], minHeight: 44, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3],
    borderRadius: theme.base.radius.lg },
  mark: { width: 36, height: 36, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.bg.hover },
  rowTexts: { flex: 1, minWidth: 0 },
  rowTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium, color: theme.tokens.text.primary },
  rowText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  rowMeta: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
}));
