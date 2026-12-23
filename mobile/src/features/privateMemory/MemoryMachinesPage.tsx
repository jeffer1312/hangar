import { Alert, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { syncLeftOut, syncProblem, type MemoryLink, type SyncCommand } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { Sheet } from '../../ui/Sheet';
import { usePalette } from '../assistant/AssistantPageParts';
import { useMachineLabels } from '../dream/useMachineLabels';
import { linkState, machinesToCheck, machinesWaiting } from './memoryPageModel';
import { useSheet } from './MemorySheets';
import { MemoryScreen } from './MemoryTab';
import { Foot, Group, Row, StateRow, Switch, Value } from './pageParts';
import { useMemoryPage, useMemoryServer } from './useMemoryPage';
import { syncProjectOf, useMemorySync, type SyncState } from './useMemorySync';

/** A linha "Máquinas" de Ajustes: a falha, quantas têm notas esperando ou tudo em dia. */
export function machinesText(state: SyncState): { text: string; tone?: 'warn' | 'error' } {
  if (state.kind === 'loading') return { text: m.comum_carregando() };
  if (state.kind === 'error') return { text: state.text, tone: 'error' };
  const waiting = machinesWaiting(state.data.links);
  const check = machinesToCheck(state.data.links);
  if (check > waiting) return { text: check === 1 ? m.mobile_memory_machines_check_one() : m.mobile_memory_machines_check({ n: check }), tone: 'warn' };
  if (waiting) return { text: waiting === 1 ? m.mobile_memory_machines_waiting_one() : m.mobile_memory_machines_waiting({ n: waiting }), tone: 'warn' };
  return { text: state.data.links.length ? m.mobile_memory_machines_ok() : '' };
}

const BLOCKS = ['places'] as const;

/** "Máquinas": como cada uma está na troca de notas e o depósito para quem está desligada. */
export function MemoryMachinesPage() {
  const server = useMemoryServer();
  const { places, reloadData } = useMemoryPage(server, BLOCKS);
  const labelOf = useMachineLabels();
  const project = syncProjectOf(places.kind === 'ok' ? places.data : null);
  const sync = useMemorySync(server, project);
  return (
    <MemoryScreen title={m.mobile_memory_machines_title()}>
      {!server ? <StateRow text={m.mobile_memory_no_server()} />
        : places.kind === 'off' ? <StateRow text={m.mobile_memory_off_hint()} />
        : places.kind === 'error' ? <StateRow error text={places.text} retryLabel={m.lista_tentar_novamente()} onRetry={reloadData} />
        : places.kind === 'ok' && !project ? <StateRow text={m.memory_sync_empty()} />
        : <Machines sync={sync} labelOf={labelOf} />}
    </MemoryScreen>
  );
}

function Machines({ sync: { state, busy, send, reload }, labelOf }: { sync: ReturnType<typeof useMemorySync>; labelOf: (machine: string) => string }) {
  const sheet = useSheet<string>();
  if (state.kind === 'loading') return <StateRow text={m.comum_carregando()} />;
  if (state.kind === 'error') return <StateRow error text={state.text} retryLabel={m.lista_tentar_novamente()} onRetry={() => void reload()} />;
  const sync = state.data;
  const host = (enabled: boolean) => {
    if (enabled) { void send({ op: 'host', enabled: true }); return; }
    // Desligar apaga os lotes guardados: as outras máquinas precisam reenviar.
    Alert.alert(m.memory_sync_stop(), m.memory_sync_stop_warning(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.memory_sync_stop(), style: 'destructive', onPress: () => void send({ op: 'host', enabled: false }) },
    ]);
  };
  const note = !sync.peers.length ? m.memory_sync_peers() : !sync.links.length ? m.memory_sync_empty() : '';
  return <>
    <View>
      <Group>
        {sync.machine ? <Row icon="Monitor" title={labelOf(sync.machine)} description={m.mobile_memory_machine_here()}
          right={<Value tone="ok" text={m.mobile_memory_machine_ok()} />} /> : null}
        {sync.links.map((link) => {
          const s = linkState(link);
          return <Row key={link.card} icon="Monitor" title={labelOf(link.peer)} label={`${labelOf(link.peer)}. ${s.text}`} chevron
            description={link.problem === 'offline' ? m.mobile_memory_machine_offline() : link.peer}
            right={<Value tone={s.tone} text={s.text} />} onPress={() => sheet.show(link.card)} />;
        })}
      </Group>
      {note ? <Foot>{note}</Foot> : null}
    </View>
    {sync.machine || sync.hosting ? <Group plain>
      <Row title={m.mobile_memory_machine_host()}
        right={<Switch value={sync.hosting} label={m.mobile_memory_machine_host()} disabled={busy} onChange={host} />} />
    </Group> : null}
    {sheet.value ? <Sheet open={sheet.open} onDismiss={sheet.gone}>
      <LinkSheet link={sync.links.find((l) => l.card === sheet.value) ?? null} peers={sync.peers} busy={busy} labelOf={labelOf} send={(c) => void send(c)} />
    </Sheet> : null}
  </>;
}

/** Uma ligação de sincronização: entrega, "Sincronizar agora" e o depósito opcional, como no painel antigo. */
function LinkSheet({ link, peers, busy, labelOf, send }: {
  link: MemoryLink | null; peers: string[]; busy: boolean; labelOf: (machine: string) => string; send: (command: SyncCommand) => void;
}) {
  const p = usePalette();
  if (!link) return <View style={styles.body}><Text style={[styles.text, { color: p.sub }]}>{m.memory_sync_empty()}</Text></View>;
  const { peer, card, approved, relay } = link;
  const local = { peer, local_card: card };
  const routes: (string | null)[] = [null, ...peers.filter((machine) => machine !== peer)];
  const problem = syncProblem(link.problem, link.blocked);
  const leftOut = approved ? syncLeftOut(link) : null;
  return (
    <View style={styles.body}>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{labelOf(peer)}</Text>
      {link.problem !== 'approval' ? <Text style={[styles.text, { color: p.sub }]}>{approved ? m.memory_sync_active() : m.memory_sync_waiting()}</Text> : null}
      {problem ? <Text selectable style={[styles.text, { color: p.danger }]} accessibilityRole="alert">{problem}</Text> : null}
      {leftOut ? <Text selectable style={[styles.text, { color: p.danger }]}>{leftOut}</Text> : null}
      {approved ? <Group>
        <Row title={m.memory_sync_progress(link)} description={m.memory_sync_delivery(link)} />
        {!link.blocked ? <Row icon="RefreshCw" accent title={m.memory_sync_retry()} description={m.memory_sync_retry_hint()} disabled={busy}
          onPress={() => send({ op: 'retry', ...local })} /> : null}
      </Group> : null}
      {approved && relay ? <Foot>{m.memory_sync_receipt()}</Foot> : null}
      {approved && (routes.length > 1 || relay) ? <View style={styles.relay}>
        <Text style={[styles.label, { color: p.sub }]} accessibilityRole="header">{m.memory_sync_relay()}</Text>
        <Group>
          {routes.map((id) => {
            const on = id === relay;
            return <Row key={id ?? '-'} title={id ? labelOf(id) : m.memory_sync_direct()} disabled={busy}
              label={id ? labelOf(id) : m.memory_sync_direct()} right={on ? <Icon name="Check" size={17} color={p.acc2} /> : null}
              onPress={() => { if (!on) send({ op: 'relay', ...local, relay: id }); }} />;
          })}
        </Group>
        <Foot>{m.memory_sync_route()}</Foot>
      </View> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[8], gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  text: { fontSize: theme.base.text.xs, lineHeight: 18 },
  label: { fontSize: theme.base.text.xs, marginHorizontal: theme.base.space[1], marginBottom: theme.base.space[1.5] },
  relay: { marginTop: theme.base.space[2] },
}));
