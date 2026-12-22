import { useEffect, useMemo, type ReactNode } from 'react';
import { ActivityIndicator, Platform, Pressable, ScrollView, Text, View } from 'react-native';
import { Stack, useRouter } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import type { Edge } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { joinNights } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Screen } from '../../ui/Screen';
import { HeaderBack, useGlassHeader } from '../../ui/glassHeader';
import { NightFailures } from './NightParts';
import { loadNightReports, useNight } from './store';

// iOS: o conteúdo rola por baixo do cabeçalho de vidro. Android: a tela começa abaixo dele.
const IOS = Platform.OS === 'ios';
const EDGES: Edge[] = IOS ? ['left', 'right'] : ['bottom', 'left', 'right'];

/** As noites de todas as máquinas, juntas, da mais nova à mais antiga; relê ao abrir a tela. */
export function useNights() {
  const reports = useNight((s) => s.reports);
  const loading = useNight((s) => s.reportsState !== 'ready');
  useEffect(() => { void loadNightReports(); }, []);
  const nights = useMemo(() => joinNights(Object.entries(reports).map(([serverId, list]) => ({ serverId, reports: list }))), [reports]);
  return { nights, loading };
}

/** Tela de relatório: cabeçalho de vidro, rolagem e os estados de quem ainda não tem o que mostrar. */
export function NightPage({ title, ready, loading, empty, children }: { title: string; ready: boolean; loading: boolean; empty: string; children: ReactNode }) {
  const { theme } = useUnistyles();
  const router = useRouter();
  const header = useGlassHeader();
  const top = useHeaderHeight();
  const failures = useNight((s) => s.reportFailures);
  const canGoBack = router.canGoBack();
  const options = useMemo(() => ({ ...header, title, headerLeft: canGoBack ? undefined : () => <HeaderBack onPress={() => router.replace('/')} /> }), [header, title, canGoBack, router]);
  return (
    <Screen edges={EDGES}>
      <Stack.Screen options={options} />
      <ScrollView contentInsetAdjustmentBehavior="automatic" contentContainerStyle={[styles.page, IOS ? null : { paddingTop: top + 8 }]}>
        {ready ? children : loading ? (
          <View style={styles.state}>
            <ActivityIndicator color={theme.tokens.text.muted} />
            <Text style={styles.muted}>{m.comum_carregando()}</Text>
          </View>
        ) : failures.length ? null : <View style={styles.state}><Text style={styles.muted}>{empty}</Text></View>}
        {/* Uma máquina fora do ar não esconde o relatório das outras, mas o que é dela falta. */}
        {loading ? null : <NightFailures failures={failures} />}
        {!loading && failures.length ? <Pressable onPress={() => void loadNightReports()} style={styles.retry} accessibilityRole="button">
          <Text style={styles.retryText}>{m.lista_tentar_novamente()}</Text>
        </Pressable> : null}
      </ScrollView>
    </Screen>
  );
}

const styles = StyleSheet.create((theme) => ({
  page: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[3] },
  state: { alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[10] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted, textAlign: 'center' },
  retry: { minHeight: 44, alignSelf: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  retryText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium, color: theme.tokens.accent.base },
}));
