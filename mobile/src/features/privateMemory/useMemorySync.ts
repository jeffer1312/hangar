import { useCallback, useEffect, useRef, useState } from 'react';
import { useFocusEffect } from 'expo-router';
import { errorText, memoryPlace, projectPlace, type MemoryPlaces, type MemorySync, type Server, type SyncCommand } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../../ui/Toast';
import type { Load } from './useMemoryPage';

export type SyncState = Exclude<Load<MemorySync>, { kind: 'off' }>;

/** O projeto por onde o pedido de troca passa; sem ele, este servidor não troca notas. */
export const syncProjectOf = (places: MemoryPlaces | null) => (places?.sync_supported ? places.projects[0]?.id : undefined);

/**
 * A troca de notas entre máquinas. Ela é da máquina inteira; o pedido passa por um projeto qualquer dela porque a rota
 * do dono é por lugar.
 */
export function useMemorySync(server: Server | null, project: string | undefined) {
  const [state, setState] = useState<SyncState>({ kind: 'loading' });
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  const send = useCallback(async (command: SyncCommand) => {
    if (!server || !project) return;
    const id = ++seq.current;
    // A releitura mantém o que já aparece.
    if (command.op === 'status') setState((prev) => (prev.kind === 'ok' ? prev : { kind: 'loading' }));
    setBusy(true);
    try {
      const data = await memoryPlace(server, projectPlace(project)).sync(command);
      if (id !== seq.current) return;
      setState({ kind: 'ok', data });
      if (command.op === 'retry') toast.ok(m.memory_sync_queued());
    } catch (e) {
      if (id !== seq.current) return;
      if (command.op === 'status') setState({ kind: 'error', text: errorText(e) });
      else toast.erro(errorText(e));
    } finally {
      if (id === seq.current) setBusy(false);
    }
  }, [server, project]);
  const reload = useCallback(() => send({ op: 'status' }), [send]);
  // Memória desligada fica sem projeto: o estado de antes manteria o número na aba.
  useEffect(() => { setState({ kind: 'loading' }); }, [server?.id, project]);
  useFocusEffect(useCallback(() => { void reload(); return () => { ++seq.current; }; }, [reload]));
  return { state, busy, send, reload };
}
