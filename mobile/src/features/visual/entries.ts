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

// Contagem de renomeações em voo por chave antiga: evita que uma releitura vazia de `old`
// (depois de o servidor mover a pasta visual e antes da resposta do rename) pode as dispensas.
const renamingKeys = new Map<string, number>();

export function isVisualRenaming(key: string): boolean {
  return (renamingKeys.get(key) ?? 0) > 0;
}

/**
 * Protege as dispensas da sessão contra poda durante uma renomeação em andamento.
 * Chame o finalizador com o nome retornado no sucesso para migrar as dispensas, ou sem
 * argumento na falha/término para apenas liberar a proteção (chamadas extras são ignoradas).
 */
export function beginVisualRename(serverId: string, oldName: string): (newName?: string) => void {
  const oldKey = visualKey(serverId, oldName);
  if (oldName) {
    renamingKeys.set(oldKey, (renamingKeys.get(oldKey) ?? 0) + 1);
  }
  let finished = false;
  return (newName?: string) => {
    if (finished) return;
    finished = true;
    if (oldName) {
      const left = (renamingKeys.get(oldKey) ?? 1) - 1;
      if (left > 0) renamingKeys.set(oldKey, left);
      else renamingKeys.delete(oldKey);
    }
    if (newName) renameVisualDismissed(serverId, oldName, newName);
  };
}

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

/** Só para os testes. */
export function _resetVisualEntriesForTests(): void {
  renamingKeys.clear();
}
