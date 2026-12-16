import { useState } from 'react';
import { useShallow } from 'zustand/react/shallow';
import type { Server } from '@hangar/core';
import { portTunnelSupported } from '../../modules/port-tunnel/support';
import { useSessions } from '../stores/sessions';

const NO_PORTS: number[] = [];

/** O túnel de portas abre neste aparelho para este servidor. Convite não tem `/api/port-tunnel`: só o dono abre por ele. */
export function useTunnelOpens(server: Server | null | undefined): boolean {
  const [supported] = useState(portTunnelSupported);
  return supported && !!server && !server.invite;
}

/** Portas que a sessão listou: o túnel só abre estas, porque o número pode vir de link e ser qualquer porta da máquina. */
export function useListedPorts(serverId: string | undefined, name: string): number[] {
  return useSessions(useShallow((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.ports?.map((p) => p.port) ?? NO_PORTS));
}
