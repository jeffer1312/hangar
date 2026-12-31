import { useCallback, useMemo, useState } from 'react';
import { Platform, Text, View } from 'react-native';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { MachineMoveSheet } from '../../../../src/features/machineMove/MachineMoveSheet';

// A ida pede menos altura que a escolha; no Android, trocar a altura da folha aberta faz ela pular.
const GOING = Platform.OS === 'ios' ? { sheetAllowedDetents: [0.85] } : {};

export default function MachineMoveRoute() {
  const params = useLocalSearchParams<{ server: string; name: string }>();
  const serverId = typeof params.server === 'string' ? params.server : '';
  const name = typeof params.name === 'string' ? params.name : '';
  const router = useRouter();
  const { theme } = useUnistyles();
  const [going, setGoing] = useState(false);
  const backgroundColor = theme.tokens.bg.base;
  const screenOptions = useMemo(() => ({ headerShown: false, contentStyle: { backgroundColor }, ...(going ? GOING : {}) }), [backgroundColor, going]);
  const open = useCallback((server: string, session: string) => router.replace(`/s/${encodeURIComponent(server)}/${encodeURIComponent(session)}` as never), [router]);
  const close = () => {
    if (router.canGoBack()) router.back();
    else open(serverId, name);
  };
  return <View style={styles.root}>
    <Stack.Screen options={screenOptions} />
    {/* O formSheet precisa medir o cabeçalho junto da rolagem, sem o cabeçalho nativo. */}
    <View collapsable={false} style={styles.header}>
      <Text accessibilityRole="header" style={styles.title} numberOfLines={1}>{m.machine_move_title()}</Text>
    </View>
    <MachineMoveSheet key={`${serverId}:${name}`} serverId={serverId} name={name} onDone={close} onOpen={open} onGoing={() => setGoing(true)} />
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Só layout: permite que a folha encontre o cabeçalho e a rolagem como filhos diretos.
  root: { flex: 1 },
  header: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  title: { textAlign: 'center', fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
}));
