import { useCallback, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { useServers } from '../../stores/servers';
import { useSettingsColors } from '../config/colors';
import type { NightFailure } from './store';

/** O nome da máquina; a que saiu do app mostra o id. */
export function useServerLabel(): (id: string) => string {
  const servers = useServers((s) => s.servers);
  return useCallback((id) => servers.find((server) => server.id === id)?.label ?? id, [servers]);
}

/** Botão de texto no meio da página: tentar de novo, limpar a busca, noites anteriores. */
export function NightLink({ label, onPress }: { label: string; onPress: () => void }) {
  const c = useSettingsColors();
  return (
    <Pressable onPress={onPress} style={styles.link} accessibilityRole="button">
      <Text style={[styles.linkText, { color: c.accentText }]}>{label}</Text>
    </Pressable>
  );
}

/** Topo da folha: o botão redondo, o título no meio e o que houver à direita. `children` fica preso embaixo dele. No
 *  iPhone a folha só desconta da rolagem um cabeçalho que seja uma view só; sem `collapsable` ela o cobre. */
export function NightTop({ title, back, onLeft, right, children }: { title: string; back?: boolean; onLeft: () => void; right?: ReactNode; children?: ReactNode }) {
  const { theme } = useUnistyles();
  return (
    <View collapsable={false} style={styles.head}>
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
      {children}
    </View>
  );
}

/** Máquinas que recusaram, cada uma com o motivo; as que ligaram continuam aparecendo ligadas. */
export function NightFailures({ failures }: { failures: readonly NightFailure[] }) {
  const label = useServerLabel();
  if (!failures.length) return null;
  return (
    <View style={styles.failures} accessibilityRole="alert" accessibilityLiveRegion="polite">
      {failures.map((failure) => (
        <Text key={failure.serverId} style={styles.failure}>
          {m.night_failed_on({ server: label(failure.serverId), error: failure.error })}
        </Text>
      ))}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  head: { paddingTop: theme.base.space[3] },
  top: { flexDirection: 'row', alignItems: 'center', minHeight: 48, paddingHorizontal: theme.base.space[3] },
  side: { minWidth: 96, alignItems: 'flex-start' },
  sideEnd: { alignItems: 'flex-end' },
  round: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  roundFace: { width: 36, height: 36, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  title: { flex: 1, textAlign: 'center', fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  link: { minHeight: 44, alignSelf: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  linkText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  failures: { gap: theme.base.space[1], paddingHorizontal: theme.base.space[1] },
  failure: { fontSize: theme.base.text.xs, color: theme.tokens.status.warning },
}));
