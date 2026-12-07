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
