import { create } from 'zustand';
import { prefs } from './prefs';

// O nome é de quando só o OpenCode tinha estrela: mudar perderia os favoritos já marcados.
const KEY = 'models.favorites.opencode';

function read(): ReadonlySet<string> {
  try {
    const saved: unknown = JSON.parse(prefs.getString(KEY) ?? '[]');
    return new Set(Array.isArray(saved) ? saved.filter((id): id is string => typeof id === 'string') : []);
  } catch { return new Set(); }
}

interface ModelFavorites { ids: ReadonlySet<string>; toggle: (id: string) => void }

/** Modelos com estrela (`modelFavoriteKey`), deste aparelho e de todos os servidores dele. */
export const useModelFavorites = create<ModelFavorites>((set, get) => ({
  ids: read(),
  toggle: (id) => {
    const ids = new Set(get().ids);
    if (!ids.delete(id)) ids.add(id);
    try { prefs.set(KEY, JSON.stringify([...ids])); } catch { /* sem armazenamento: vale até fechar o app */ }
    set({ ids });
  },
}));
