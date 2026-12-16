import { useEffect, useState } from 'react';
import { Platform, View } from 'react-native';
import { useRouter } from 'expo-router';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet } from 'react-native-unistyles';
import { errorText, startAssistantCard } from '@hangar/core';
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
  const card = pending?.card.type === 'task' ? pending.card : null;
  const lost = !card || !server;
  // Rota restaurada ou recarregada perde o cartão (vive só na memória): volta à conversa em vez de tela vazia.
  useEffect(() => { if (lost) router.replace('/assistant' as never); }, [lost, router]);
  if (!card || !server) return <Screen><View /></Screen>;
  // Só a sessão que nasceu marca o cartão: cancelar o formulário deixa ele aberto. O "Abrir sessão" do cartão procura
  // na máquina do Assistente: criada em outra, o cartão fica marcado sem o atalho.
  const created = (bornOn: string, session: string) => {
    clearPendingStart();
    startAssistantCard(server, card.id, bornOn === server.id ? session : undefined).catch((e: unknown) =>
      toast.erro(m.assistant_start_failed({ error: errorText(e) })));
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
