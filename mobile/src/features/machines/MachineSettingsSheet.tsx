import { useEffect, useRef, useState } from 'react';
import { Alert, Platform, View, type LayoutChangeEvent, type ScrollView } from 'react-native';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { useUnistyles } from 'react-native-unistyles';
import { baseOf, getConfigForServer, type Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { useConnect } from '../connect/connectStore';
import { Notice, useMachineAction } from './parts';
import { confirmMachineRoute, normalizeUrl } from './api';
import { MachineField, MachineGroup, MachineRow, type MachineView } from './MachineRows';
import { MachinePage } from './MachinePage';
import { MachineConnection } from './MachineConnection';
import { ServerSettings } from './ServerSettings';
import { MachineOperations } from './MachineOperations';
import { PeerSettings } from './PeerSettings';
import { MachineDevices } from './MachineDevices';
import { AutoReportSetting } from './AutoReportSetting';
import { TelemetrySetting } from './TelemetrySetting';
import { DevModeSetting } from './DevModeSetting';
import { TagEditor } from '../tags/TagEditor';
import { MachineSync } from '../mainMachine/Differences';
import { MachineSend, SendBar, useMachineSend } from '../mainMachine/MachineSend';
import * as m from '@hangar/core/src/paraglide/messages';

export function useForgetMachine(onForgot?: () => void) {
  const alive = useRef(true);
  const pending = useRef(false);
  useEffect(() => { alive.current = true; return () => { alive.current = false; pending.current = false; }; }, []);
  return (server: Server) => {
    if (!alive.current || pending.current) return;
    pending.current = true;
    const cancel = () => { pending.current = false; };
    Alert.alert(m.config_servidores_remover({ nome: server.label }), m.mobile_machines_leave_body({ name: server.label }), [
      { text: m.comum_cancelar(), style: 'cancel', onPress: cancel },
      { text: m.mobile_machines_leave(), style: 'destructive', onPress: () => {
        if (!alive.current || !pending.current) return;
        pending.current = false;
        useConnect.getState().forgetServer(server); onForgot?.();
      } },
    ], { cancelable: true, onDismiss: cancel });
  };
}

export function MachineSettings({ server, view, focus, onNavigate, onClose }: {
  server: Server; view: MachineView; focus?: 'telemetry'; onNavigate: (view: MachineView) => void; onClose: () => void;
}) {
  if (view === 'connection' || view === 'discover' || view === 'remote') return <MachineConnection server={server} view={view} onNavigate={onNavigate} />;
  if (view === 'identity' || view === 'terminal' || view === 'diagnostics') return <ServerSettings server={server} view={view} />;
  if (view === 'name') return <NamePage server={server} onNavigate={onNavigate} onClose={onClose} />;
  if (view === 'tag') return <MachinePage title={m.tags_machine_title()}><TagEditor target={{ kind: 'machine', server }} /></MachinePage>;
  if (view === 'devices') return <MachinePage title={m.machine_devices_title()}><MachineDevices server={server} /></MachinePage>;
  if (view === 'peers') return <MachinePage title={m.mobile_machines_peers_title()}><PeerSettings server={server} /></MachinePage>;
  if (view === 'maintenance') return <MaintenancePage server={server} focus={focus} />;
  if (view === 'advanced') return <MachinePage title={m.mobile_machines_advanced_title()}>
    <MachineGroup>
      <MachineRow title={m.mobile_machines_identity_title()} onPress={() => onNavigate('identity')} />
      <MachineRow title={m.mobile_machines_terminal_title()} onPress={() => onNavigate('terminal')} />
      <MachineRow title={m.mobile_machines_diagnostics_title()} onPress={() => onNavigate('diagnostics')} />
      <MachineRow title={m.mobile_machines_peers_title()} onPress={() => onNavigate('peers')} />
    </MachineGroup>
  </MachinePage>;
  return <MachineEditor server={server} onNavigate={onNavigate} onClose={onClose} />;
}

function MaintenancePage({ server, focus }: { server: Server; focus?: 'telemetry' }) {
  const scroll = useRef<ScrollView>(null);
  const header = useHeaderHeight();
  const { theme } = useUnistyles();
  const telemetry = <TelemetrySetting key={`telemetry-${server.id}`} server={server} />;
  // Aberta pelo cartão da telemetria: a linha fica à vista enquanto carrega; depois do primeiro toque nela, não rola mais.
  const touched = useRef(false);
  const reveal = (e: LayoutChangeEvent) => !touched.current && scroll.current?.scrollTo({
    y: Math.max(0, e.nativeEvent.layout.y - (Platform.OS === 'ios' ? header : 0) - theme.base.space[2]) });
  return <MachinePage title={m.mobile_machines_maintenance()} scrollRef={scroll}>
    <MachineOperations server={server} /><AutoReportSetting key={`auto-report-${server.id}`} server={server} />
    {focus === 'telemetry' ? <View onLayout={reveal} onTouchStart={() => { touched.current = true; }} style={{ gap: theme.base.space[4] }}>{telemetry}</View> : telemetry}
    <DevModeSetting server={server} />
  </MachinePage>;
}

function MachineEditor({ server, onNavigate, onClose }: {
  server: Server; onNavigate: (view: MachineView) => void; onClose: () => void;
}) {
  const connection = useSessions((state) => state.byServer.find((entry) => entry.server.id === server.id));
  const route = baseOf(server);
  const status = connection?.error ? connection.error === 'offline' ? m.mobile_machines_offline() : connection.error : !connection?.loaded ? m.mobile_machines_connection_pending()
    : route === server.lan?.url ? m.mobile_machines_local_address()
    : route === server.remote?.url || /\.ts\.net(?::|\/|$)/.test(route) ? m.mobile_machines_remote_address()
    : m.mobile_machines_saved_address();
  const forget = useForgetMachine(onClose);
  const test = useMachineAction();
  const sending = useMachineSend(server);
  return <MachinePage title={server.label} bottom={sending && sending.view.state !== 'blocked' ? <SendBar server={server} sending={sending} onDone={onClose} /> : undefined}>
    {sending ? <MachineSend server={server} sending={sending} /> : null}
    <MachineGroup>
      <MachineRow title={m.mobile_machines_connection_title()} value={status} onPress={() => onNavigate('connection')} />
      <MachineRow title={m.mobile_machines_name_tag()} onPress={() => onNavigate('name')} />
      <MachineRow title={m.mobile_machines_maintenance()} onPress={() => onNavigate('maintenance')} />
      <MachineRow title={m.machine_devices_title()} onPress={() => onNavigate('devices')} />
      <MachineRow title={test.busy ? m.mobile_machines_busy() : m.config_maquinas_testar()} action disabled={test.busy}
        onPress={() => test.run(() => getConfigForServer(server, 15_000), () => {}, m.config_maquinas_conexao_ok())} />
      <MachineRow title={m.mobile_machines_advanced_title()} onPress={() => onNavigate('advanced')} />
      <MachineRow title={m.mobile_machines_leave()} danger action onPress={() => forget(server)} />
    </MachineGroup>
    <Notice text={test.error} error /><Notice text={test.message} />
    <MachineSync server={server} onNavigate={onNavigate} sending={!!sending} />
  </MachinePage>;
}

function NamePage({ server, onNavigate, onClose }: { server: Server; onNavigate: (view: MachineView) => void; onClose: () => void }) {
  const [label, setLabel] = useState(server.label);
  const [address, setAddress] = useState(server.baseUrl);
  const local = useMachineAction();
  const save = () => local.run(async (signal) => {
    const baseUrl = normalizeUrl(address);
    const confirmedIdentity = baseUrl !== server.baseUrl ? (await confirmMachineRoute(server, baseUrl, signal)).id : undefined;
    return { label: label.trim() || server.label, baseUrl, confirmedIdentity };
  }, (patch) => {
    const current = useServers.getState().servers.find((s) => s.id === server.id);
    if (!current || current.baseUrl !== server.baseUrl || current.token !== server.token) throw new Error(m.mobile_machines_entry_changed());
    useServers.getState().update(server.id, { label: patch.label, baseUrl: patch.baseUrl });
    if (patch.confirmedIdentity) useServers.getState().rememberLan(server.id, { url: '', id: patch.confirmedIdentity }, { ...server, baseUrl: patch.baseUrl });
    if (patch.baseUrl !== server.baseUrl) onClose();
  }, m.mobile_machines_saved());
  return <MachinePage title={m.mobile_machines_name_tag()} save={{ onPress: save, disabled: local.busy || label === server.label && address === server.baseUrl, busy: local.busy }}>
    <MachineGroup>
      <MachineField label={m.mobile_machines_label()} value={label} onChangeText={setLabel} editable={!local.busy} />
      <MachineField label={m.mobile_machines_endpoint()} value={address} onChangeText={setAddress} editable={!local.busy} keyboardType="url" stacked />
      <MachineRow title={m.tags_machine_title()} disabled={local.busy} onPress={() => onNavigate('tag')} />
    </MachineGroup>
    <Notice text={local.error} error /><Notice text={local.message} />
  </MachinePage>;
}
