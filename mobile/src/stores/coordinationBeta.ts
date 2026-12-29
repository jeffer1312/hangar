import { create } from 'zustand';
import { getCoordinationBeta, type ActiveChildren, type Server } from '@hangar/core';

interface CoordinationBetaState {
  enabledByServer: Record<string, boolean>;
  loadedByServer: Record<string, boolean>;
  showAllBySession: Record<string, boolean>;
  /** Filhas ligadas ativas por quem as abriu (`servidor::nome`), recontadas a cada publicação da lista, com ou sem o Beta. */
  activeChildren: Record<string, ActiveChildren>;
  ensureLoaded: (server: Server | undefined) => void;
  setServerEnabled: (serverId: string, enabled: boolean) => void;
  toggleShowAll: (sessionKey: string) => void;
  setActiveChildren: (children: Record<string, ActiveChildren>) => void;
}

const inFlight = new Set<string>();
// Leitura que falhou espera antes de repetir: a lista e o chat pedem de novo a cada montagem.
const retryAt = new Map<string, number>();
const RETRY_AFTER_MS = 60_000;

/** A conversa esconde os recados e as falas internas da coordenação. */
export function hidesInternalReplies(serverId: string, name: string): boolean {
  const s = useCoordinationBeta.getState();
  return !!s.enabledByServer[serverId] && !s.showAllBySession[`${serverId}::${name}`];
}

export const useCoordinationBeta = create<CoordinationBetaState>((set, get) => ({
  enabledByServer: {},
  loadedByServer: {},
  showAllBySession: {},
  activeChildren: {},
  ensureLoaded: (server) => {
    if (!server) return;
    const { loadedByServer } = get();
    if (loadedByServer[server.id] || inFlight.has(server.id) || (retryAt.get(server.id) ?? 0) > Date.now()) return;
    inFlight.add(server.id);
    void getCoordinationBeta(server)
      .then((res) => {
        set((s) => (s.loadedByServer[server.id] ? s : {
          enabledByServer: { ...s.enabledByServer, [server.id]: res.enabled },
          loadedByServer: { ...s.loadedByServer, [server.id]: true },
        }));
      })
      .catch((err) => {
        retryAt.set(server.id, Date.now() + RETRY_AFTER_MS);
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
  setActiveChildren: (children) => {
    const prev = get().activeChildren;
    const keys = Object.keys(children);
    if (keys.length === Object.keys(prev).length && keys.every((k) => prev[k]?.count === children[k].count && prev[k].helper === children[k].helper)) return;
    set({ activeChildren: children });
  },
  toggleShowAll: (sessionKey) => {
    set((s) => ({
      showAllBySession: { ...s.showAllBySession, [sessionKey]: !s.showAllBySession[sessionKey] },
    }));
  },
}));
