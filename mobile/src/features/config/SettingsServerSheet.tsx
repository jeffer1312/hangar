import { useMemo, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { ownServers, useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { Sheet, type SheetRef } from '../../ui/Sheet';
import { useSettingsColors } from './colors';
import { listedRows } from '../bench/listedSessions';
import { formatServerSessions } from './SettingsTopBar';

/** Folha nativa de escolha do servidor configurado: monta a lista só da abertura até o fechamento. */
export function SettingsServerSheet({ open, onClose }: { open: boolean; onClose: () => void }) {
  const sheetRef = useRef<SheetRef>(null);
  const openRef = useRef(open);
  openRef.current = open;
  // Monta os filhos no mesmo render em que open vira true, antes do present() do TrueSheet.
  const [shown, setShown] = useState(open);
  if (open && !shown) setShown(true);

  function handleDismiss() {
    setShown(false);
    onClose();
  }

  function handleDidPresent() {
    // Se open virou false durante um present() pendente, fecha assim que concluir.
    if (!openRef.current) {
      sheetRef.current?.dismiss().catch(() => {});
    }
  }

  return (
    <Sheet ref={sheetRef} open={open} onDidPresent={handleDidPresent} onDismiss={handleDismiss} onPresentError={handleDismiss} sizes={['medium', 'large']} scrollable>
      {shown ? <ServerSheetBody onClose={onClose} /> : null}
    </Sheet>
  );
}

/** Corpo montado só enquanto a folha está aberta para evitar assinaturas de sessões quando fechada. */
function ServerSheetBody({ onClose }: { onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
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

  return (
    <View style={styles.body}>
      <Text style={[styles.title, { color: c.text }]} accessibilityRole="header">
        {m.native_settings_server_sheet_title()}
      </Text>
      <ScrollView
        style={styles.scroll}
        contentContainerStyle={styles.list}
        nestedScrollEnabled
        keyboardShouldPersistTaps="handled"
      >
        {servers.map((server) => {
          const selected = server.id === activeId;
          const bucket = byServer.find((b) => b.server.id === server.id);
          const dotColor = bucket?.error
            ? theme.tokens.status.error
            : bucket?.loaded
              ? theme.tokens.status.success
              : theme.tokens.text.muted;
          // Falha transitória de acompanhamento (ex.: queda de SSE) não vira aviso na linha.
          const statusText = bucket?.error
            ? null
            : bucket?.loaded
              ? `${m.native_connected()} · ${formatServerSessions(listedRows(bucket.sessions).length)}`
              : m.lista_carregando();
          const a11yLabel = bucket?.error === 'offline'
            ? m.lista_servidor_offline({ label: server.label })
            : statusText
              ? `${server.label}, ${statusText}`
              : server.label;
          return (
            <Pressable
              key={server.id}
              onPress={() => select(server.id)}
              accessibilityRole="button"
              accessibilityState={{ selected }}
              accessibilityLabel={a11yLabel}
              style={({ pressed }) => [
                styles.option,
                selected && { backgroundColor: c.accentDim },
                pressed && { backgroundColor: c.hover },
              ]}
            >
              <View style={[styles.dot, { backgroundColor: dotColor }]} />
              <View style={styles.optionText}>
                <Text style={[styles.optionTitle, { color: c.text }]} numberOfLines={1}>{server.label}</Text>
                {statusText ? (
                  <Text style={[styles.optionSub, { color: c.muted }]} numberOfLines={1}>{statusText}</Text>
                ) : null}
              </View>
              {selected ? <Icon name="Check" size={18} color={c.accentText} /> : null}
            </Pressable>
          );
        })}
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: {
    flex: 1,
    paddingHorizontal: theme.base.space[4],
  },
  title: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    paddingHorizontal: theme.base.space[1],
    marginBottom: theme.base.space[3],
  },
  scroll: { flex: 1 },
  list: { gap: theme.base.space[1], paddingBottom: theme.base.space[5] },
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
