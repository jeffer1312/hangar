import type { ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useServers } from '../../stores/servers';
import type { NightFailure } from './store';

/** Topo da folha: o botão redondo, o título no meio e o que houver à direita. */
export function NightTop({ title, back, onLeft, right }: { title: string; back?: boolean; onLeft: () => void; right?: ReactNode }) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.top}>
      <View style={styles.side}>
        <Pressable onPress={onLeft} style={styles.round} accessibilityRole="button" accessibilityLabel={back ? m.comum_voltar() : m.native_close()}>
          <View style={[styles.roundFace, { backgroundColor: theme.tokens.fillSubtle }]}>
            <Icon name={back ? 'ChevronLeft' : 'X'} size={18} color={theme.tokens.text.primary} />
          </View>
        </Pressable>
      </View>
      <Text style={styles.title} accessibilityRole="header" numberOfLines={1}>{title}</Text>
      <View style={[styles.side, styles.sideEnd]}>{right}</View>
    </View>
  );
}

/** Máquinas que recusaram, cada uma com o motivo; as que ligaram continuam aparecendo ligadas. */
export function NightFailures({ failures }: { failures: readonly NightFailure[] }) {
  const servers = useServers((s) => s.servers);
  if (!failures.length) return null;
  return (
    <View style={styles.failures} accessibilityRole="alert" accessibilityLiveRegion="polite">
      {failures.map((failure) => (
        <Text key={failure.serverId} style={styles.failure}>
          {m.night_failed_on({ server: servers.find((server) => server.id === failure.serverId)?.label ?? failure.serverId, error: failure.error })}
        </Text>
      ))}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  top: { flexDirection: 'row', alignItems: 'center', minHeight: 48, paddingHorizontal: theme.base.space[3] },
  side: { minWidth: 96, alignItems: 'flex-start' },
  sideEnd: { alignItems: 'flex-end' },
  round: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  roundFace: { width: 36, height: 36, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  title: { flex: 1, textAlign: 'center', fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  failures: { gap: theme.base.space[1], paddingHorizontal: theme.base.space[1] },
  failure: { fontSize: theme.base.text.xs, color: theme.tokens.status.warning },
}));
