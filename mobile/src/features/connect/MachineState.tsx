import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ConnectMachine } from '@hangar/core';
import { ownServers, useServers } from '../../stores/servers';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { machineStatus, removedFromApp, sameMachine, useConnect, type MachineStatus } from './connectStore';
import * as m from '@hangar/core/src/paraglide/messages';

export function useMachineStatus(machine: ConnectMachine): MachineStatus {
  // O mapa inteiro, e não só a linha: tirar e adicionar mudam a memória guardada, que não redesenha sozinha.
  const entries = useConnect((s) => s.entries);
  const account = useConnect((s) => s.account);
  const access = useConnect((s) => (s.device?.status === 'pending' || s.device?.status === 'revoked' ? 'blocked'
    : !s.device && s.deviceError ? 'unknown' : 'ok'));
  const server = useServers((s) => ownServers(s.servers).find((candidate) => sameMachine(candidate, machine)));
  return machineStatus(machine, { server, entry: entries[machine.machine_id], access, removed: !!account && removedFromApp(account, machine) });
}

/** Pelo toque: vibra conforme entrou ou falhou. */
export function addToApp(machine: ConnectMachine) {
  haptic.selection();
  void useConnect.getState().enter(machine).then((saved) => {
    if (saved) haptic.success();
    else if (useConnect.getState().entries[machine.machine_id]?.phase === 'failed') haptic.error();
  });
}

/** `entered`: as palavras da tela "Você entrou". */
export function stateLabel({ kind }: MachineStatus, entered = false): string {
  switch (kind) {
    case 'in': return entered ? m.connect_row_connected() : m.connect_row_in_app();
    case 'adding': return entered ? m.connect_row_connecting() : m.connect_row_adding();
    case 'waiting': return m.connect_row_waiting();
    case 'off': return m.connect_row_when_on();
    case 'removed': return m.connect_row_add();
    case 'failed': return m.connect_retry();
    case 'refused': return m.connect_reenter();
    case 'unknown': return '';
  }
}

/** A situação do computador à direita da linha; o que espera a pessoa vem como botão. */
export function MachineState({ machine, status, entered }: { machine: ConnectMachine; status: MachineStatus; entered?: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const { kind } = status;
  const label = stateLabel(status, entered);
  if (kind === 'removed' || kind === 'failed' || kind === 'refused') {
    return <Pressable accessibilityRole="button" accessibilityLabel={`${label}, ${machine.name}`} hitSlop={8} onPress={() => addToApp(machine)}
      style={({ pressed }) => [styles.button, { backgroundColor: theme.tokens.text.primary, opacity: pressed ? 0.7 : 1 }]}>
      <Text style={[styles.buttonText, { color: theme.tokens.bg.base }]}>{label}</Text>
    </Pressable>;
  }
  const color = kind === 'in' ? theme.tokens.status.success : kind === 'adding' ? c.accentText : c.muted;
  return <View style={styles.state}>
    {kind === 'in' ? <Icon name="Check" size={14} color={color} /> : null}
    <Text style={[styles.text, { color }]}>{label}</Text>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  state: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], flexShrink: 1 },
  text: { fontSize: theme.base.text.xs, textAlign: 'right', flexShrink: 1 },
  button: { minHeight: 32, justifyContent: 'center', borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3] },
  buttonText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
