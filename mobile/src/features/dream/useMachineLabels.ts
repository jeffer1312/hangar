import { useCallback, useMemo, useState } from 'react';
import { useFocusEffect } from 'expo-router';
import { getDreamConfig, type DreamConfig, type Server } from '@hangar/core';
import { ownServers, useServers } from '../../stores/servers';

/** O nome que o app dá à máquina; a que nenhum servidor diz ser fica com o id dela. */
export const machineLabel = (servers: Server[], configs: Record<string, DreamConfig>, machine: string) =>
  servers.find((s) => (configs[s.id]?.this_machine ?? s.lan?.id) === machine)?.label ?? machine;

/** Só os nomes das máquinas, sem o estado nem o andamento ao vivo do sonho que o `useDream` abre. */
export function useMachineLabels() {
  const all = useServers((s) => s.servers);
  const servers = useMemo(() => ownServers(all), [all]);
  const [configs, setConfigs] = useState<Record<string, DreamConfig>>({});
  useFocusEffect(useCallback(() => {
    let live = true;
    for (const s of servers) {
      // Servidor que não respondeu: a máquina dele aparece pelo id.
      getDreamConfig(s).then((config) => { if (live) setConfigs((c) => ({ ...c, [s.id]: config })); }, () => {});
    }
    return () => { live = false; };
  }, [servers]));
  return useCallback((machine: string) => machineLabel(servers, configs, machine), [servers, configs]);
}
