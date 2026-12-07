import { Alert } from 'react-native';
import { cancelMachineMove, knownMachineId, machineIdOf, machineLabel, machineMoveBack, machineMoveBackCanForce, machineMoveErrorText,
  ownUpdatableServers, type Server } from '@hangar/core';
import { isDemoUrl } from '../../net/demo';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';

/** As máquinas do dono que podem receber uma sessão: as mesmas que a Nova conversa oferece. */
export const moveMachines = (list: readonly Server[]): Server[] => ownUpdatableServers(list).filter((s) => !isDemoUrl(`${s.baseUrl}/`));

/** O nome que a lista mostra para a máquina de id `id` (o que ela informa); sem a máquina no app, o próprio id. */
export function useMachineName(id: string): string {
  const server = useServers((s) => s.servers.find((x) => knownMachineId(x) === id) ?? null);
  const tags = useSessions((s) => (server ? s.tags?.[server.id] ?? null : null));
  return server ? machineLabel(server, tags) : id;
}

/** O mesmo nome lido na hora, sem assinar as stores: para o rótulo do leitor de tela e a ação da linha. */
export function machineNameOf(id: string): string {
  const server = useServers.getState().servers.find((x) => knownMachineId(x) === id) ?? null;
  return server ? machineLabel(server, useSessions.getState().tags?.[server.id] ?? null) : id;
}

/** A máquina do app com o id que ela informa: primeiro pelo que o app já aprendeu, senão perguntando a cada uma. */
export async function serverOfMachine(id: string): Promise<Server | null> {
  const own = moveMachines(useServers.getState().servers);
  const known = own.find((s) => knownMachineId(s) === id);
  if (known) return known;
  const ids = await Promise.all(own.map(machineIdOf));
  return own[ids.indexOf(id)] ?? null;
}

const serverOf = (serverId: string) => useServers.getState().servers.find((x) => x.id === serverId) ?? null;

// Alerta, não toast: a linha da lista carrega este módulo, e o toast puxaria o sonner para todo lugar que a desenha.
const showError = (e: unknown) => Alert.alert(m.machine_move_title(), machineMoveErrorText(e));

/** "Voltar aqui" com o destino mudo: pede o desfazer a ele e, sem resposta, deixa a pessoa escolher voltar mesmo assim. */
export async function moveBackHere(serverId: string, moveId: string, machine: string): Promise<void> {
  const server = serverOf(serverId);
  if (!server) { showError(new Error(m.chat_servidor_removido())); return; }
  try {
    await machineMoveBack(server, moveId);
  } catch (e) {
    // Só a recusa que a máquina da sessão marca com `params.force` (a outra muda) admite voltar mesmo assim.
    if (!machineMoveBackCanForce(e)) { showError(e); return; }
    Alert.alert(m.machine_move_back_force_title({ machine }), `${machineMoveErrorText(e)}\n\n${m.machine_move_back_force_body({ machine })}`, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.machine_move_back_force(), style: 'destructive',
        onPress: () => { machineMoveBack(server, moveId, true).catch(showError); } },
    ]);
  }
}

export async function cancelMove(serverId: string, name: string): Promise<void> {
  const server = serverOf(serverId);
  if (!server) { showError(new Error(m.chat_servidor_removido())); return; }
  await cancelMachineMove(server, name).catch(showError);
}
