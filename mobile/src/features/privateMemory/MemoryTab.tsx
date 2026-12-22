import type { ReactNode } from 'react';
import { RefreshControl, View } from 'react-native';
import { Stack } from 'expo-router';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../config/Pagina';
import { useMemory } from './MemoryModel';
import { StateRow } from './pageParts';

/** Casca de cada aba e das telas empilhadas da Memória: uma coluna de blocos. */
function MemoryColumn({ children }: { children: ReactNode }) {
  return <View style={styles.column}>{children}</View>;
}

/** Tela empilhada sobre as abas, com o título no cabeçalho. */
export function MemoryScreen({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Pagina>
      <Stack.Screen options={{ title }} />
      <MemoryColumn>{children}</MemoryColumn>
    </Pagina>
  );
}

export function MemoryTab({ children }: { children: ReactNode }) {
  const { server, refreshing, refresh } = useMemory();
  return (
    <Pagina refreshControl={<RefreshControl refreshing={refreshing} onRefresh={() => void refresh()} />}>
      <MemoryColumn>{server ? children : <StateRow text={m.mobile_memory_no_server()} />}</MemoryColumn>
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  column: { gap: theme.base.space[5], paddingHorizontal: theme.base.space[1] },
}));
