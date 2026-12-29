import { useMemo } from 'react';
import { Platform, Pressable, Text, View } from 'react-native';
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
  const name = <Text style={[styles.title, { color: c.text }]} numberOfLines={1} adjustsFontSizeToFit accessibilityRole="header">{title}</Text>;
  if (!server) return name;
  const where = (
    <View style={styles.server}>
      <View style={[styles.dot, { backgroundColor: server.color }]} />
      <Text style={[styles.serverLabel, { color: c.muted }]} numberOfLines={1} adjustsFontSizeToFit>{server.label}</Text>
      {server.canSwitch ? <Icon name="ChevronDown" size={12} color={c.muted} /> : null}
    </View>
  );
  return (
    <View style={styles.block}>
      <View pointerEvents="none">{name}</View>
      {server.canSwitch ? (
        <Pressable style={styles.picker} onPress={onOpenServer}
          // O toque cobre o título, mas o leitor de tela continua anunciando a conexão separadamente.
          hitSlop={{ top: 44, bottom: 8 }}
          accessibilityRole="button" accessibilityLabel={server.connectionLabel}
          accessibilityHint={m.native_settings_switch_server()}>
          {where}
        </Pressable>
      ) : <View accessible accessibilityLabel={server.connectionLabel}>{where}</View>}
    </View>
  );
}

// No iPhone o vidro da pilha já acrescenta espaço em volta do ícone.
const ACTION_SIZE = Platform.OS === 'ios' && Number.parseInt(Platform.Version, 10) >= 26 ? 26 : 44;
export function SettingsHeaderAction({ icon, label, onPress }: { icon: IconName; label: string; onPress: () => void }) {
  const c = useSettingsColors();
  const paired = icon === 'Search' || icon === 'ChevronLeft';
  const side = paired ? ACTION_SIZE : 44;
  return (
    <Pressable onPress={onPress} hitSlop={(44 - side) / 2} accessibilityRole="button" accessibilityLabel={label}
      style={[styles.action, { width: side, height: side }]}>
      <Icon name={icon} size={icon === 'ChevronLeft' ? 22 : 20} color={paired ? c.accent : c.text} />
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  block: { alignItems: 'center', justifyContent: 'center', minHeight: 44, maxWidth: 220 },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  picker: { alignSelf: 'stretch', alignItems: 'center' },
  server: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  serverLabel: { flexShrink: 1, fontSize: theme.base.text.xs },
  action: { alignItems: 'center', justifyContent: 'center' },
}));
