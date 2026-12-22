import { useEffect, useMemo, useRef } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Glass } from '../../ui/Glass';
import { Icon } from '../../ui/Icon';
import { useSettingsColors } from './colors';
import { listedRows } from '../bench/listedSessions';

const PRESS_EASE = Easing.bezier(0.23, 1, 0.32, 1);
const PRESS_RETENTION = { top: 10, bottom: 10, left: 10, right: 10 } as const;

export type SettingsServerInfo = {
  id: string;
  label: string;
  color: string;
  offline: boolean;
  connectionLabel: string;
  /** Resumo neutro exibido só quando conectado sem erro; falhas transitórias ficam fora da linha de metadados. */
  sessionsSummary: string | null;
  canSwitch: boolean;
};

export function formatServerSessions(count: number): string {
  return count === 1
    ? m.native_settings_server_sessions_1()
    : m.native_settings_server_sessions({ n: String(count) });
}

/** Estado do servidor ativo para o cabeçalho e a pílula da barra superior; devolve `null` sem servidor próprio. */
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
  const sessionsSummary = !bucket?.error && bucket?.loaded
    ? `${m.native_connected()} · ${formatServerSessions(listedRows(bucket.sessions).length)}`
    : null;
  return {
    id: active.id,
    label: active.label,
    color,
    offline,
    connectionLabel,
    sessionsSummary,
    canSwitch: servers.length > 1,
  };
}

/** Altura inicial reservada no topo do ScrollView antes da primeira medição por `onLayout`. */
export const SETTINGS_TOP_BAR_HEIGHT = 64;

/** Barra fixa logo abaixo do cabeçalho nativo: pílula de Busca + pílula do Servidor ativo. */
export function SettingsTopBar({ server, topOffset, onHeightChange, onOpenSearch, onOpenServer }: {
  server: SettingsServerInfo | null;
  topOffset: number;
  onHeightChange?: (height: number) => void;
  onOpenSearch: () => void;
  onOpenServer: () => void;
}) {
  const c = useSettingsColors();
  const reduced = useReducedMotion();

  const searchScale = useSharedValue(1);
  const serverScale = useSharedValue(1);
  const swapOpacity = useSharedValue(1);
  const prevServerId = useRef(server?.id ?? null);

  useEffect(() => {
    const nextId = server?.id ?? null;
    if (prevServerId.current && nextId && prevServerId.current !== nextId && !reduced) {
      swapOpacity.value = withSequence(
        withTiming(0.35, { duration: 85, easing: PRESS_EASE }),
        withTiming(1, { duration: 140, easing: PRESS_EASE }),
      );
    }
    prevServerId.current = nextId;
  }, [reduced, server?.id, swapOpacity]);

  const searchAnim = useAnimatedStyle(() => ({ transform: [{ scale: searchScale.value }] }));
  const serverAnim = useAnimatedStyle(() => ({ transform: [{ scale: serverScale.value }] }));
  const swapAnim = useAnimatedStyle(() => ({ opacity: swapOpacity.value }));

  const pressTo = (sv: { value: number }, to: number) => {
    if (reduced) return;
    sv.value = withTiming(to, { duration: 120, easing: PRESS_EASE });
  };

  return (
    <View
      style={[styles.bar, { top: topOffset }]}
      pointerEvents="box-none"
      onLayout={(event) => {
        const measured = Math.ceil(event.nativeEvent.layout.height);
        if (measured > 0) onHeightChange?.(measured);
      }}
    >
      <Animated.View style={[styles.searchFlex, searchAnim]}>
        {/* Glass fica por fora para manter a bolinha como primeiro View colorido dentro do botão. */}
        <Glass variant="chrome" style={styles.pillGlass}>
          <Pressable
            onPress={onOpenSearch}
            onPressIn={() => pressTo(searchScale, 0.96)}
            onPressOut={() => pressTo(searchScale, 1)}
            pressRetentionOffset={PRESS_RETENTION}
            hitSlop={4}
            accessibilityRole="button"
            accessibilityLabel={m.native_settings_search()}
            style={styles.searchPress}
          >
            <Icon name="Search" size={16} color={c.muted} />
            <Text style={[styles.searchLabel, { color: c.muted }]} numberOfLines={1}>{m.native_settings_search()}</Text>
          </Pressable>
        </Glass>
      </Animated.View>

      {server ? (
        <Animated.View style={[styles.serverWrap, serverAnim]}>
          <Glass variant="chrome" style={styles.pillGlass}>
            {server.canSwitch ? (
              <Pressable
                onPress={onOpenServer}
                onPressIn={() => pressTo(serverScale, 0.96)}
                onPressOut={() => pressTo(serverScale, 1)}
                pressRetentionOffset={PRESS_RETENTION}
                hitSlop={4}
                accessibilityRole="button"
                accessibilityLabel={server.connectionLabel}
                accessibilityHint={m.native_settings_switch_server()}
                style={styles.serverPress}
              >
                <Animated.View style={[styles.serverInner, swapAnim]}>
                  <View style={[styles.dot, { backgroundColor: server.color }]} />
                  <Text style={[styles.serverLabel, { color: c.text }]} numberOfLines={1}>{server.label}</Text>
                  <Icon name="ChevronDown" size={12} color={c.muted} />
                </Animated.View>
              </Pressable>
            ) : (
              <View style={styles.serverPress} accessible accessibilityLabel={server.connectionLabel}>
                <View style={styles.serverInner}>
                  <View style={[styles.dot, { backgroundColor: server.color }]} />
                  <Text style={[styles.serverLabel, { color: c.text }]} numberOfLines={1}>{server.label}</Text>
                </View>
              </View>
            )}
          </Glass>
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  bar: {
    position: 'absolute',
    left: 0,
    right: 0,
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  searchFlex: { flex: 1, minWidth: 0 },
  serverWrap: { maxWidth: '48%', flexShrink: 1 },
  pillGlass: { borderRadius: theme.base.radius.full },
  searchPress: {
    minHeight: 48,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[4],
  },
  searchLabel: { flex: 1, fontSize: theme.base.text.sm },
  serverPress: {
    minHeight: 48,
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[3],
  },
  serverInner: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  serverLabel: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
