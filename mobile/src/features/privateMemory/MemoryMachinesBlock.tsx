import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { errorText, memoryPlace, projectPlace, syncProblem, type MemoryLink, type MemorySync, type Server, type SyncCommand } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import { Sheet } from '../../ui/Sheet';
import { TourAnchor } from '../tour/TourAnchor';
import { Icon } from '../../ui/Icon';
import { usePalette } from '../assistant/AssistantPageParts';
import { useSheet } from './MemorySheets';
import { Foot, Group, Row, Section, StateRow, Switch, Value } from './pageParts';
import { linkState } from './memoryPageModel';

type State = { kind: 'loading' } | { kind: 'error'; text: string } | { kind: 'ok'; data: MemorySync };

/**
 * "Máquinas": como cada uma está na troca de notas e o depósito para quem está desligada. A troca é da máquina; o pedido
 * passa por um projeto qualquer dela porque a rota do dono é por lugar.
 */
export function MemoryMachinesBlock({ server, project, labelOf }: { server: Server; project: string; labelOf: (machine: string) => string }) {
  const [state, setState] = useState<State>({ kind: 'loading' });
  const [busy, setBusy] = useState(false);
  const sheet = useSheet<string>();
  const seq = useRef(0);
  const send = useCallback(async (command: SyncCommand) => {
    const id = ++seq.current;
    if (command.op === 'status') setState({ kind: 'loading' });
    setBusy(true);
    try {
      const data = await memoryPlace(server, projectPlace(project)).sync(command);
      if (id !== seq.current) return;
      setState({ kind: 'ok', data });
      if (command.op === 'retry') toast.ok(m.memory_sync_queued());
    } catch (e) {
      if (id !== seq.current) return;
      if (command.op === 'status') setState({ kind: 'error', text: errorText(e) });
      else toast.erro(errorText(e));
    } finally {
      if (id === seq.current) setBusy(false);
    }
  }, [server, project]);
  useEffect(() => { void send({ op: 'status' }); return () => { ++seq.current; }; }, [send]);

  const title = m.mobile_memory_machines_title();
  if (state.kind === 'loading') return <Section title={title}><StateRow text={m.comum_carregando()} /></Section>;
  if (state.kind === 'error') {
    return <Section title={title}>
      <StateRow error text={state.text} retryLabel={m.lista_tentar_novamente()} onRetry={() => void send({ op: 'status' })} />
    </Section>;
  }
  const sync = state.data;
  const host = (enabled: boolean) => {
    if (enabled) { void send({ op: 'host', enabled: true }); return; }
    // Desligar apaga os lotes guardados: as outras máquinas precisam reenviar.
    Alert.alert(m.memory_sync_stop(), m.memory_sync_stop_warning(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.memory_sync_stop(), style: 'destructive', onPress: () => void send({ op: 'host', enabled: false }) },
    ]);
  };
  return (
    <TourAnchor id="settings-memory-sync"><Section title={title}>
      <Group>
        {sync.machine ? <Row icon="Monitor" title={labelOf(sync.machine)} description={m.mobile_memory_machine_here()}
          right={<Value tone="ok" text={m.mobile_memory_machine_ok()} />} /> : null}
        {sync.links.map((link) => {
          const s = linkState(link);
          return <Row key={link.card} icon="Monitor" title={labelOf(link.peer)} chevron
            description={link.problem === 'offline' ? m.mobile_memory_machine_offline() : link.peer}
            right={<Value tone={s.tone} text={s.text} />} onPress={() => sheet.show(link.card)} />;
        })}
        {sync.machine || sync.hosting ? <Row title={m.mobile_memory_machine_host()}
          right={<Switch value={sync.hosting} label={m.mobile_memory_machine_host()} disabled={busy} onChange={host} />} /> : null}
      </Group>
      {!sync.peers.length ? <Foot>{m.memory_sync_peers()}</Foot> : !sync.links.length ? <Foot>{m.memory_sync_empty()}</Foot> : null}
      {sheet.value ? <Sheet open={sheet.open} onDismiss={sheet.gone}>
        <LinkSheet link={sync.links.find((l) => l.card === sheet.value) ?? null} peers={sync.peers} busy={busy} labelOf={labelOf} send={(c) => void send(c)} />
      </Sheet> : null}
    </Section></TourAnchor>
  );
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
  return (
    <View style={styles.body}>
      <Text style={[styles.title, { color: p.ink }]} accessibilityRole="header">{labelOf(peer)}</Text>
      <Text style={[styles.text, { color: p.sub }]}>{approved ? m.memory_sync_active() : m.memory_sync_waiting()}</Text>
      {problem ? <Text selectable style={[styles.text, { color: p.danger }]} accessibilityRole="alert">{problem}</Text> : null}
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
