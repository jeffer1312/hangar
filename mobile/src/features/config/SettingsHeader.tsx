import { useMemo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors } from './colors';

export type SettingsServerInfo = {
  id: string;
  label: string;
  color: string;
  offline: boolean;
  connectionLabel: string;
  canSwitch: boolean;
};

export function formatServerSessions(count: number): string {
  return count === 1
    ? m.native_settings_server_sessions_1()
    : m.native_settings_server_sessions({ n: String(count) });
}

/** Estado do servidor ativo para o cabeçalho; devolve `null` sem servidor próprio. */
export function useActiveSettingsServer(): SettingsServerInfo | null {
  const { theme } = useUnistyles();
  const byServer = useSessions((s) => s.byServer);
  const allServers = useServers((s) => s.servers);
  const servers = useMemo(() => ownServers(allServers), [allServers]);
  const activeId = useServers((s) => s.activeId);
  const active = servers.find((s) => s.id === activeId) ?? null;
  if (!active) return null;
  const bucket = byServer.find((b) => b.server.id === activeId);
  const offline = bucket?.error === 'offline';
  const color = bucket?.error
    ? theme.tokens.status.error
    : bucket?.loaded
      ? theme.tokens.status.success
      : theme.tokens.text.muted;
  const connectionLabel = bucket?.error
    ? offline ? m.lista_servidor_offline({ label: active.label }) : `${active.label}, ${bucket.error}`
    : bucket?.loaded ? `${active.label}, ${m.native_connected()}` : active.label;
  return {
    id: active.id,
    label: active.label,
    color,
    offline,
    connectionLabel,
    canSwitch: servers.length > 1,
  };
}

/** Título da raiz e dos grupos: o servidor em que as páginas mexem fica embaixo, e tocar troca de servidor. */
export function SettingsHeaderTitle({ title, server, onOpenServer }: { title: string; server: SettingsServerInfo | null; onOpenServer: () => void }) {
  const c = useSettingsColors();
  const name = <Text style={[styles.title, { color: c.text }]} numberOfLines={1} accessibilityRole="header">{title}</Text>;
  if (!server) return name;
  const where = (
    <View style={styles.server}>
      <View style={[styles.dot, { backgroundColor: server.color }]} />
      <Text style={[styles.serverLabel, { color: c.muted }]} numberOfLines={1}>{server.label}</Text>
      {server.canSwitch ? <Icon name="ChevronDown" size={12} color={c.muted} /> : null}
    </View>
  );
  return (
    <View style={styles.block}>
      {name}
      {server.canSwitch ? (
        <Pressable
          onPress={onOpenServer}
          // O nome cabe na barra; o toque de 44 pt sobe por cima do título.
          hitSlop={{ top: 20, bottom: 8, left: 24, right: 24 }}
          accessibilityRole="button"
          accessibilityLabel={server.connectionLabel}
          accessibilityHint={m.native_settings_switch_server()}
        >
          {where}
        </Pressable>
      ) : <View accessible accessibilityLabel={server.connectionLabel}>{where}</View>}
    </View>
  );
}

/** Ação da direita do cabeçalho: a busca, o "Como funciona". */
export function SettingsHeaderAction({ icon, label, onPress }: { icon: IconName; label: string; onPress: () => void }) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label} style={styles.action}>
      <Icon name={icon} size={20} color={c.text} />
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  block: { alignItems: 'center', maxWidth: 220 },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  server: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  serverLabel: { flexShrink: 1, fontSize: theme.base.text.xxs },
  action: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
}));
