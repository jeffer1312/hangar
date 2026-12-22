import { createContext, useContext, useState, type ReactNode } from 'react';
import { useDream } from '../dream/useDream';
import { useMemorySync } from './useMemorySync';
import { useDreamRuns, useMemoryPage, useMemoryServer } from './useMemoryPage';

function useMemoryModel() {
  const server = useMemoryServer();
  const d = useDream();
  const page = useMemoryPage(server);
  const runs = useDreamRuns(d.dreamer);
  const places = page.places.kind === 'ok' ? page.places.data : null;
  const syncProject = places?.sync_supported ? places.projects[0]?.id : undefined;
  const sync = useMemorySync(server, syncProject);
  const [refreshing, setRefreshing] = useState(false);
  const refresh = async () => {
    setRefreshing(true);
    try { await Promise.all([d.refresh(), page.load(), sync.reload()]); runs.reload(); } finally { setRefreshing(false); }
  };
  return { server, d, page, places, runs: runs.runs, sync, canSync: !!syncProject, refreshing, refresh };
}

const Context = createContext<ReturnType<typeof useMemoryModel> | null>(null);

/** Um estado só para as cinco abas da Memória: trocar de aba não lê nada de novo. */
export function MemoryProvider({ children }: { children: ReactNode }) {
  return <Context.Provider value={useMemoryModel()}>{children}</Context.Provider>;
}

export function useMemory() {
  const model = useContext(Context);
  if (!model) throw new Error('useMemory outside MemoryProvider');
  return model;
}
