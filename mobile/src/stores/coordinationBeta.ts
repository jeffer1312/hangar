import { create } from 'zustand';
import { getCoordinationBeta, type Server } from '@hangar/core';

interface CoordinationBetaState {
  enabledByServer: Record<string, boolean>;
  loadedByServer: Record<string, boolean>;
  showAllBySession: Record<string, boolean>;
  ensureLoaded: (server: Server | undefined) => void;
  setServerEnabled: (serverId: string, enabled: boolean) => void;
  toggleShowAll: (sessionKey: string) => void;
}

const inFlight = new Set<string>();

export const useCoordinationBeta = create<CoordinationBetaState>((set, get) => ({
  enabledByServer: {},
  loadedByServer: {},
  showAllBySession: {},
  ensureLoaded: (server) => {
    if (!server) return;
    const { loadedByServer } = get();
    if (loadedByServer[server.id] || inFlight.has(server.id)) return;
    inFlight.add(server.id);
    void getCoordinationBeta(server)
      .then((res) => {
        set((s) => (s.loadedByServer[server.id] ? s : {
          enabledByServer: { ...s.enabledByServer, [server.id]: res.enabled },
          loadedByServer: { ...s.loadedByServer, [server.id]: true },
        }));
      })
      .catch((err) => {
        console.warn('[coordinationBeta] read failed', server.id, err);
      })
      .finally(() => {
        inFlight.delete(server.id);
      });
  },
  setServerEnabled: (serverId, enabled) => {
    set((s) => ({
      enabledByServer: { ...s.enabledByServer, [serverId]: enabled },
      loadedByServer: { ...s.loadedByServer, [serverId]: true },
    }));
  },
  toggleShowAll: (sessionKey) => {
    set((s) => ({
      showAllBySession: { ...s.showAllBySession, [sessionKey]: !s.showAllBySession[sessionKey] },
    }));
  },
}));
