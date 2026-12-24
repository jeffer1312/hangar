import { create } from 'zustand';
import { prefs } from './prefs';

const KEY = 'models.favorites.opencode';

function read(): ReadonlySet<string> {
  try {
    const saved: unknown = JSON.parse(prefs.getString(KEY) ?? '[]');
    return new Set(Array.isArray(saved) ? saved.filter((id): id is string => typeof id === 'string') : []);
  } catch { return new Set(); }
}

interface OpenCodeFavorites { ids: ReadonlySet<string>; toggle: (id: string) => void }

/** Modelos do OpenCode com estrela (`provedor/modelo`), deste aparelho e de todos os servidores dele. */
export const useOpenCodeFavorites = create<OpenCodeFavorites>((set, get) => ({
  ids: read(),
  toggle: (id) => {
    const ids = new Set(get().ids);
    if (!ids.delete(id)) ids.add(id);
    try { prefs.set(KEY, JSON.stringify([...ids])); } catch { /* sem armazenamento: vale até fechar o app */ }
    set({ ids });
  },
}));
