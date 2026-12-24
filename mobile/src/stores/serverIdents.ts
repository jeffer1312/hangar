import { useMemo } from 'react';
import { useShallow } from 'zustand/shallow';
import { knownMachineId, type Server } from '@hangar/core';
import { useServers } from './servers';

const identOf = (srv: Server) => knownMachineId(srv) || srv.label || srv.id;

/** As mesmas de `useServerIdents`, para quem já tem a lista de servidores na mão. */
export const serverIdents = (servers: readonly Server[]): ReadonlyMap<string, string> => new Map(servers.map((srv) => [srv.id, identOf(srv)]));

/** Nome de cada máquina na rede do Hangar, por id do servidor neste aparelho: é ele que vem em `<máquina>::<sessão>`. */
export function useServerIdents(): ReadonlyMap<string, string> {
  const entries = useServers(useShallow((s) => s.servers.map((srv) => `${srv.id}\0${identOf(srv)}`)));
  return useMemo(() => new Map(entries.map((entry) => entry.split('\0') as [string, string])), [entries]);
}
