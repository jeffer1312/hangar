import { create } from 'zustand';
import { isCompareMode, type CompareMode } from '@hangar/core';
import { prefs } from './prefs';

const KEY = 'pages.compare';

function read(): CompareMode | null {
  try {
    const saved = prefs.getString(KEY);
    return isCompareMode(saved) ? saved : null;
  } catch { return null; }
}

/** Cortina ou lado a lado nas páginas de antes e depois deste aparelho; nula enquanto a pessoa não escolheu, e a página usa o padrão dela. */
export const useCompareMode = create<{ mode: CompareMode | null; choose: (mode: CompareMode) => void }>((set) => ({
  mode: read(),
  choose: (mode) => {
    try { prefs.set(KEY, mode); } catch { /* sem armazenamento: vale até fechar o app */ }
    set({ mode });
  },
}));
