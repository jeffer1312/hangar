import { useEffect } from 'react';
import { create } from 'zustand';
import { getAgentModels, type AgentModels, type Server } from '@hangar/core';

const FRESH_MS = 60_000;
// Leitura que falhou ou voltou incompleta é refeita antes.
const RETRY_MS = 5_000;
// Quanto o servidor espera a primeira leitura das contas que ainda não têm lista.
const FIRST_READ_MS = 8_000;

export interface ServerModels {
  /** `null`: servidor sem a rota. */
  data?: AgentModels | null;
  error?: boolean;
  readAt?: number;
  busy?: boolean;
}

/** Os modelos de cada servidor para o `@`, só em memória. */
export const useAgentModelsStore = create<{ byServer: Record<string, ServerModels> }>(() => ({ byServer: {} }));

function put(id: string, patch: ServerModels) {
  useAgentModelsStore.setState((s) => ({ byServer: { ...s.byServer, [id]: { ...s.byServer[id], ...patch } } }));
}

/** `force`: o "Tentar de novo" da pessoa não espera o prazo da última leitura. */
export async function ensureAgentModels(server: Server, force = false): Promise<void> {
  const held = useAgentModelsStore.getState().byServer[server.id];
  const whole = !held?.error && !held?.data?.loading.length;
  if (held?.busy || (!force && held?.readAt !== undefined && Date.now() - held.readAt < (whole ? FRESH_MS : RETRY_MS))) return;
  put(server.id, { busy: true });
  try {
    let data = await getAgentModels(server);
    put(server.id, { data, error: false });
    if (data?.loading.length) {
      data = await getAgentModels(server, FIRST_READ_MS);
      put(server.id, { data });
    }
  } catch {
    // A lista de antes continua valendo.
    put(server.id, { error: true });
  } finally {
    put(server.id, { busy: false, readAt: Date.now() });
  }
}

/** A lista do servidor da conversa, lida quando o `@` abre. Convidado não tem as contas do dono. */
export function useAgentModels(server: Server | null, open: boolean): ServerModels | undefined {
  const own = server && !server.invite ? server : null;
  const held = useAgentModelsStore((s) => (own ? s.byServer[own.id] : undefined));
  useEffect(() => { if (open && own) void ensureAgentModels(own); }, [open, own]);
  // Conta que passou do prazo da leitura: relê até a lista ficar completa.
  const pending = !held?.busy && !!held?.data?.loading.length;
  useEffect(() => {
    if (!open || !own || !pending) return;
    const timer = setInterval(() => void ensureAgentModels(own), RETRY_MS);
    return () => clearInterval(timer);
  }, [open, own, pending]);
  return held;
}
