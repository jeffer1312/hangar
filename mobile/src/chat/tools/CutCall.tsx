import { useContext, useEffect, useLayoutEffect, useRef } from 'react';
import { ActivityIndicator, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ChatEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { CallLoadContext } from './workDetail';

/** No lugar do conteúdo de uma chamada aberta cujo texto ficou no servidor: busca ao aparecer e sai quando ela chega inteira. */
export function CutCall({ use }: { use: ChatEvent }) {
  const { theme } = useUnistyles();
  const { loads, load } = useContext(CallLoadContext);
  const state = loads[use.id];
  // Aberta de novo depois de uma falha, tenta de novo; montada, a falha espera o toque.
  const asked = useRef<string | null>(null);
  useEffect(() => {
    if (state === undefined || asked.current !== use.id) load(use);
    asked.current = use.id;
  }, [state, load, use]);
  return state === 'failed' ? (
    <Pressable onPress={() => load(use)} style={styles.action} accessibilityRole="button">
      <Text style={[styles.actionText, { color: theme.tokens.status.warning }]}>{m.mobile_work_failed()}</Text>
    </Pressable>
  ) : <View style={styles.action} accessibilityLabel={m.comum_carregando()}><ActivityIndicator size="small" /></View>;
}

/** O conteúdo que chega com a linha aberta pausa a lista de novo: o indicador é baixo, e ela voltaria a acompanhar o fim. */
export function usePauseOnArrival(waiting: boolean, open: boolean, onExpand?: () => void): void {
  const waited = useRef(false);
  useLayoutEffect(() => {
    if (waited.current && open && !waiting) onExpand?.();
    waited.current = open && waiting;
  }, [waiting, open, onExpand]);
}

const styles = StyleSheet.create((theme) => ({
  action: { minHeight: 44, justifyContent: 'center', alignItems: 'flex-start', paddingHorizontal: theme.base.space[1] },
  actionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
