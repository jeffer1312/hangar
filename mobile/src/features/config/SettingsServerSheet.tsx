import { useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { useSettingsColors } from './colors';

/** Folha nativa de escolha do servidor configurado: monta a lista só da abertura até o fechamento. */
export function SettingsServerSheet({ open, onClose }: { open: boolean; onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  // O TrueSheet dispara present() no efeito do filho antes do pai: precisa montar os filhos no mesmo render em que open vira true.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);

  const allServers = useServers((s) => s.servers);
  const servers = useMemo(() => ownServers(allServers), [allServers]);
  const activeId = useServers((s) => s.activeId);
  const byServer = useSessions((s) => s.byServer);

  function select(id: string) {
    if (id !== activeId) {
      haptic.selection();
      useServers.getState().setActive(id);
    }
    onClose();
  }

  function handleDismiss() {
    setShown(false);
    onClose();
  }

  return (
    <Sheet open={open} onDismiss={handleDismiss} onPresentError={handleDismiss} sizes={['auto']}>
      {shown ? (
        <View style={styles.body}>
          <Text style={[styles.title, { color: c.text }]} accessibilityRole="header">
            {m.native_settings_server_sheet_title()}
          </Text>
          <View style={styles.list}>
            {servers.map((server) => {
              const selected = server.id === activeId;
              const bucket = byServer.find((b) => b.server.id === server.id);
              const dotColor = bucket?.error
                ? theme.tokens.status.error
                : bucket?.loaded
                  ? theme.tokens.status.success
                  : theme.tokens.text.muted;
              const statusText = bucket?.error
                ? bucket.error === 'offline' ? m.status_dot_down() : bucket.error
                : bucket?.loaded
                  ? `${m.native_connected()} · ${m.native_settings_server_sessions({ n: String(bucket.sessions.length) })}`
                  : m.lista_carregando();
              return (
                <Pressable
                  key={server.id}
                  onPress={() => select(server.id)}
                  accessibilityRole="button"
                  accessibilityState={{ selected }}
                  accessibilityLabel={`${server.label}, ${statusText}`}
                  style={({ pressed }) => [
                    styles.option,
                    selected && { backgroundColor: c.accentDim },
                    pressed && { backgroundColor: c.hover },
                  ]}
                >
                  <View style={[styles.dot, { backgroundColor: dotColor }]} />
                  <View style={styles.optionText}>
                    <Text style={[styles.optionTitle, { color: c.text }]} numberOfLines={1}>{server.label}</Text>
                    <Text style={[styles.optionSub, { color: c.muted }]} numberOfLines={1}>{statusText}</Text>
                  </View>
                  {selected ? <Icon name="Check" size={18} color={c.accentText} /> : null}
                </Pressable>
              );
            })}
          </View>
        </View>
      ) : null}
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: {
    paddingHorizontal: theme.base.space[4],
    paddingBottom: theme.base.space[5],
  },
  title: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    paddingHorizontal: theme.base.space[1],
    marginBottom: theme.base.space[3],
  },
  list: { gap: theme.base.space[1] },
  option: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
    borderRadius: theme.base.radius.md,
  },
  dot: { width: 10, height: 10, borderRadius: theme.base.radius.full },
  optionText: { flex: 1, minWidth: 0 },
  optionTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  optionSub: { fontSize: theme.base.text.xs, marginTop: theme.base.space[0.5], fontVariant: ['tabular-nums'] },
}));
