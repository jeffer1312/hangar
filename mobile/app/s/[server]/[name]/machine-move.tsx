import { useMemo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { Stack, useLocalSearchParams, useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Icon } from '../../../../src/ui/Icon';
import * as m from '@hangar/core/src/paraglide/messages';
import { MachineMoveSheet } from '../../../../src/features/machineMove/MachineMoveSheet';

export default function MachineMoveRoute() {
  const params = useLocalSearchParams<{ server: string; name: string }>();
  const serverId = typeof params.server === 'string' ? params.server : '';
  const name = typeof params.name === 'string' ? params.name : '';
  const router = useRouter();
  const { theme } = useUnistyles();
  const backgroundColor = theme.tokens.bg.base;
  const screenOptions = useMemo(() => ({ headerShown: false, contentStyle: { backgroundColor } }), [backgroundColor]);
  const close = () => {
    if (router.canGoBack()) router.back();
    else router.replace(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}` as never);
  };
  return <View style={styles.root}>
    <Stack.Screen options={screenOptions} />
    {/* O formSheet precisa medir o cabeçalho junto da rolagem, sem o cabeçalho nativo. */}
    <View collapsable={false} style={styles.header}>
      <Pressable accessibilityRole="button" accessibilityLabel={m.comum_voltar()} onPress={close} style={styles.back}>
        <Icon name="ChevronLeft" size={22} color={theme.tokens.text.secondary} />
      </Pressable>
      <Text accessibilityRole="header" style={styles.title} numberOfLines={1}>{m.machine_move_title()}</Text>
    </View>
    <MachineMoveSheet key={`${serverId}:${name}`} serverId={serverId} name={name} onDone={close} />
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Só layout: permite que a folha encontre o cabeçalho e a rolagem como filhos diretos.
  root: { flex: 1 },
  header: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[2] },
  title: { flex: 1, fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  back: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
}));
