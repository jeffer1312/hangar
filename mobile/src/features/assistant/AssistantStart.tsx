import { useState } from 'react';
import { Platform, View } from 'react-native';
import { useRouter } from 'expo-router';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import { startAssistantCard } from '@hangar/core';
import { Screen } from '../../ui/Screen';
import { toast } from '../../ui/Toast';
import { CreateSessionSheet } from '../create/CreateSessionSheet';
import { useServers } from '../../stores/servers';
import { clearPendingStart, peekPendingStart } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** Iniciar do cartão de tarefa: a Nova sessão completa, já com máquina, pasta, agente e o pedido inteiro à vista. */
export function AssistantStart() {
  const router = useRouter();
  const [pending] = useState(peekPendingStart);
  const server = useServers((s) => s.servers.find((x) => x.id === pending?.serverId));
  const close = () => { clearPendingStart(); if (router.canGoBack()) router.back(); else router.replace('/'); };
  if (!pending || pending.card.type !== 'task' || !server) return <Screen><View /></Screen>;
  const { card } = pending;
  // Só a sessão que nasceu marca o cartão: cancelar o formulário deixa ele aberto.
  const created = () => {
    clearPendingStart();
    startAssistantCard(server, card.id).catch((e: unknown) =>
      toast.erro(m.assistant_start_failed({ error: e instanceof Error ? e.message : m.assistant_error_generic() })));
  };
  return (
    <Screen independent={Platform.OS !== 'android'}>
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.wrap}>
        <CreateSessionSheet layout="form" onClose={close} onCreated={created}
          initial={{ server: server.id, cwd: card.cwd ?? undefined, provider: card.provider ?? undefined, prompt: card.context, promptLabel: m.assistant_start_prompt_label() }} />
      </KeyboardAvoidingView>
    </Screen>
  );
}

const styles = StyleSheet.create(() => ({
  wrap: { flex: 1, backgroundColor: 'transparent' },
}));
