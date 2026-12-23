import { useMemo } from 'react';
import { useShallow } from 'zustand/shallow';
import { useServers } from './servers';

/** Nome de cada máquina na rede do Hangar, por id do servidor neste aparelho: é ele que vem em `<máquina>::<sessão>`. */
export function useServerIdents(): ReadonlyMap<string, string> {
  const entries = useServers(useShallow((s) => s.servers.map((srv) => `${srv.id}\0${srv.lan?.id || srv.remote?.id || srv.connect?.id || srv.label || srv.id}`)));
  return useMemo(() => new Map(entries.map((entry) => entry.split('\0') as [string, string])), [entries]);
}
