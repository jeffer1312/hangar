import { create } from 'zustand';
import type { VisualListing } from '@hangar/core';

// A parte leve do store dos prints: a linha da sessão lê daqui sem puxar o store dos servidores.
export interface VisualEntry {
  listing: VisualListing | null;
  error: string | null;
  loading: boolean;
  /** Pares dispensados do cartão na conversa (continuam visíveis na aba Revisão). */
  dismissed?: readonly string[];
}

export const EMPTY: VisualEntry = { listing: null, error: null, loading: false };
export const visualKey = (serverId: string, name: string) => `${serverId}::${name}`;

export const useVisualStore = create<{ entries: Record<string, VisualEntry> }>(() => ({ entries: {} }));

/** Migra apenas os IDs dispensados quando a sessão é renomeada (sem mexer em leituras em voo). */
export function renameVisualDismissed(serverId: string, oldName: string, newName: string): void {
  if (!oldName || !newName || oldName === newName) return;
  const oldKey = visualKey(serverId, oldName);
  const newKey = visualKey(serverId, newName);
  useVisualStore.setState((s) => {
    const prev = s.entries[oldKey];
    if (!prev?.dismissed?.length) return s;
    const nextEntry = s.entries[newKey] ?? EMPTY;
    const merged = Array.from(new Set([...(nextEntry.dismissed ?? []), ...prev.dismissed]));
    const { dismissed: _removed, ...restOld } = prev;
    return {
      entries: {
        ...s.entries,
        [oldKey]: restOld,
        [newKey]: { ...nextEntry, dismissed: merged },
      },
    };
  });
}
