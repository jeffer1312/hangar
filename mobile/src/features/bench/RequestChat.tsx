import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { benchRequestFailure, getBenchRequestChat, type ChatEvent, type Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { MessageList } from '../../chat/MessageList';
import { Screen } from '../../ui/Screen';
import { MachineHelp } from '../machines/MachineRows';
import { Status, useLoad } from './benchLoad';

/** A conversa inteira de uma resposta, só para ler: a sessão dela já fechou. */
export function BenchRequestChat({ server, runId, answerId }: { server: Server; runId: string; answerId: string }) {
  const header = useHeaderHeight();
  const [load, retry] = useLoad<ChatEvent[]>(() => getBenchRequestChat(server, runId, answerId), `${server.id}|${server.baseUrl}|${runId}|${answerId}`,
    { failure: (e) => benchRequestFailure(e).text });
  return <Screen edges={['bottom', 'left', 'right']}>
    <View style={[styles.page, { paddingTop: header }]}>
      <View style={styles.note}><MachineHelp>{m.native_bench_request_chat_note()}</MachineHelp></View>
      <Status load={load} retry={retry}>{(events) => (events.length
        ? <View style={styles.page}><MessageList preserveToolGroupPosition alignItemsAtEnd={false} events={events} preview="" olderFailed="" onLoadOlder={() => {}} pending={[]}
          serverId={server.id} stateEvent={null} /></View>
        : <MachineHelp>{m.native_bench_request_chat_empty()}</MachineHelp>)}</Status>
    </View>
  </Screen>;
}

const styles = StyleSheet.create((theme) => ({
  page: { flex: 1 },
  note: { paddingVertical: theme.base.space[2] },
}));
