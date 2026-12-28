import { useEffect } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { ConnectMachine } from '@hangar/core';
import { ownServers, useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { LoginSubmit } from '../login/LoginFields';
import { Notice } from '../machines/parts';
import { ConnectMark } from './ConnectHero';
import { ConnectMachines, useAccountPolling } from './ConnectMachines';
import { MachineState, useMachineStatus } from './MachineState';
import { sameMachine, useConnect } from './connectStore';
import * as m from '@hangar/core/src/paraglide/messages';

/** A conta aberta: logo depois de entrar, "Você entrou"; no resto, os computadores e os ajustes dela.
 *  `exit`: a tela não tem voltar, então mostra o caminho para as sessões. */
export function AccountHome({ exit = false, onDone, onPassword }: { exit?: boolean; onDone: () => void; onPassword: () => void }) {
  const entered = useConnect((s) => s.entered);
  // Esperando a liberação, sem acesso ou sem saber: quem explica é a tela da conta.
  const held = useConnect((s) => !!s.deviceError || s.device?.status === 'pending' || s.device?.status === 'revoked');
  const hasServer = useServers((s) => ownServers(s.servers).some((server) => !server.disabled));
  useEffect(() => () => useConnect.getState().leaveEntered(), []);
  if (entered && !held) {
    return <Entered created={entered.created} onPassword={onPassword} onContinue={() => {
      haptic.selection();
      useConnect.getState().leaveEntered();
      if (hasServer) onDone();
    }} />;
  }
  return <>
    <ConnectMachines />
    {exit && hasServer ? <LoginSubmit label={m.connect_computer_open()} blocked={false} onPress={onDone} /> : null}
  </>;
}

function Entered({ created, onContinue, onPassword }: { created: boolean; onContinue: () => void; onPassword: () => void }) {
  const c = useSettingsColors();
  const machines = useConnect((s) => s.machines);
  const error = useConnect((s) => s.machinesError);
  const loading = useConnect((s) => s.loadingMachines);
  useAccountPolling();
  const empty = machines?.length === 0;
  const allIn = useServers((s) => !!machines?.every((machine) => ownServers(s.servers).some((server) => !server.disabled && sameMachine(server, machine))));
  return <View style={styles.page}>
    <View style={styles.header}>
      <ConnectMark size={64} />
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{m.connect_entered_title()}</Text>
      {machines?.length ? <Text style={[styles.subtitle, { color: c.muted }]}>{allIn ? m.connect_entered_subtitle() : m.connect_computers_title()}</Text> : null}
      {empty ? <Text style={[styles.subtitle, { color: c.muted }]}>{m.connect_entered_empty()}</Text> : null}
    </View>
    {machines === null && !error ? <Text accessibilityLiveRegion="polite" style={[styles.subtitle, { color: c.muted }]}>{m.comum_carregando()}</Text> : null}
    {machines?.length ? <View style={styles.rows}>{machines.map((machine) => <EnteredRow key={machine.machine_id} machine={machine} />)}</View> : null}
    <Notice text={error} error />
    {error ? <TextLink label={m.connect_retry()} disabled={loading} onPress={() => { void useConnect.getState().refreshMachines(); }} /> : null}
    <LoginSubmit label={m.login_continue()} blocked={false} onPress={onContinue} />
    {empty && created ? <TextLink label={m.connect_entered_other_account()} onPress={onPassword} /> : null}
  </View>;
}

function EnteredRow({ machine }: { machine: ConnectMachine }) {
  const c = useSettingsColors();
  const status = useMachineStatus(machine);
  return <View style={[styles.row, { borderColor: c.border, backgroundColor: c.inset }]}>
    <Icon name="Monitor" size={20} color={c.muted} />
    <View style={styles.rowTexts}>
      <Text style={[styles.name, { color: c.text }]}>{machine.name}</Text>
      {status.error ? <Text style={[styles.reason, { color: c.muted }]}>{status.error}</Text> : null}
    </View>
    <MachineState machine={machine} status={status} entered />
  </View>;
}

function TextLink({ label, disabled, onPress }: { label: string; disabled?: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled: !!disabled }} disabled={disabled} style={styles.link}
    onPress={() => { haptic.selection(); onPress(); }}>
    <Text style={[styles.linkText, { color: c.muted }]}>{label}</Text>
  </Pressable>;
}

const styles = StyleSheet.create((theme) => ({
  page: { gap: theme.base.space[5] },
  header: { alignItems: 'center', gap: theme.base.space[2] },
  title: { ...theme.type.title, textAlign: 'center' },
  subtitle: { fontSize: theme.base.text.sm, textAlign: 'center', lineHeight: 21 },
  rows: { gap: theme.base.space[2] },
  row: { minHeight: 64, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.lg },
  rowTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.medium },
  reason: { fontSize: theme.base.text.xs, lineHeight: 19 },
  link: { minHeight: 44, justifyContent: 'center', alignItems: 'center' },
  linkText: { ...theme.type.control },
}));
