import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { withAlpha } from '../config/colors';
import type { AssistantIntegration, AssistantIntegrationLogo as AssistantLogo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// Logos oficiais das marcas (Wikimedia Commons), como estão: aqui o app aparece como o dono o reconhece.
export const LOGOS: Record<AssistantLogo, number> = {
  gmail: require('../../../assets/logos/gmail.svg') as number,
  googlecalendar: require('../../../assets/logos/gcal.svg') as number,
  slack: require('../../../assets/logos/slack.svg') as number,
};

const READS: Record<AssistantLogo, () => string> = {
  gmail: m.assistant_apps_gmail, googlecalendar: m.assistant_apps_calendar, slack: m.assistant_apps_slack,
};

export function AppLogo({ logo, size = 36 }: { logo: AssistantLogo; size?: number }) {
  const { theme } = useUnistyles();
  return <View style={[styles.tile, { width: size, height: size, borderColor: theme.tokens.border.subtle, backgroundColor: theme.tokens.bg.base }]}>
    <Image source={LOGOS[logo]} style={{ width: size * 0.6, height: size * 0.6 }} contentFit="contain" accessible={false} />
  </View>;
}

/** Topo da conversa enquanto Gmail, Google Agenda ou Slack não estiver conectado. */
export function AppsCard({ apps, onConnect }: { apps: AssistantIntegration[]; onConnect: () => void }) {
  return <View style={styles.card}>
    <Text style={styles.title} accessibilityRole="header">{m.assistant_apps_title()}</Text>
    {apps.map((app) => <AppRow key={app.id} app={app} onConnect={onConnect} />)}
  </View>;
}

/** Um app com o estado real e a ação dele. `tick`: conectado e lido pelo Assistente vira ✓. */
export function AppRow({ app, onConnect, tick = false }: { app: AssistantIntegration; onConnect: () => void; tick?: boolean }) {
  const { theme } = useUnistyles();
  const ok = theme.tokens.status.success;
  const warn = theme.tokens.status.warning;
  return <View style={styles.row}>
    {app.logo ? <AppLogo logo={app.logo} /> : null}
    <View style={styles.texts}>
      <Text style={styles.name} numberOfLines={1}>{app.name}</Text>
      {app.logo ? <Text style={styles.reads} numberOfLines={2}>{READS[app.logo]()}</Text> : null}
    </View>
    {app.status === 'connected' && tick && app.readable ? <View accessible accessibilityLabel={`${app.name}: ${m.assistant_apps_connected()}`}
        style={[styles.chip, { backgroundColor: withAlpha(ok, 0.12) }]}>
      <Icon name="Check" size={14} color={ok} />
    </View>
    : app.status === 'connected' ? <View style={[styles.chip, { backgroundColor: withAlpha(ok, 0.12) }]}>
      <View style={[styles.dot, { backgroundColor: ok }]} />
      <Text style={[styles.chipText, { color: ok }]}>{m.assistant_apps_connected()}</Text>
    </View>
    : app.status === 'auth_required' ? <Pressable onPress={onConnect} hitSlop={8} accessibilityRole="button"
        accessibilityLabel={`${app.name}: ${m.assistant_apps_login()}`} style={[styles.chip, { backgroundColor: withAlpha(warn, 0.12) }]}>
      <Text style={[styles.chipText, { color: warn }]}>{m.assistant_apps_login()}</Text>
    </Pressable>
    : <Pressable onPress={onConnect} hitSlop={8} accessibilityRole="button" accessibilityLabel={`${m.assistant_apps_connect()} ${app.name}`}
        style={({ pressed }) => [styles.chip, { backgroundColor: theme.tokens.text.primary, opacity: pressed ? 0.8 : 1 }]}>
      <Text style={[styles.chipText, { color: theme.tokens.bg.base }]}>{m.assistant_apps_connect()}</Text>
    </Pressable>}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { alignSelf: 'stretch', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.lg,
    borderWidth: 1, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme) },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44 },
  tile: { borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  reads: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1] },
  dot: { width: 6, height: 6, borderRadius: theme.base.radius.full },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
