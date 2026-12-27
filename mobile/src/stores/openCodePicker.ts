import { create } from 'zustand';
import { OFFER_ALL } from '@hangar/core';
import { prefs } from './prefs';

const KEY = 'models.picker.opencode';
const MAX_RECENTS = 8;

function read(): { filter: string; recents: string[] } {
  try {
    const saved = JSON.parse(prefs.getString(KEY) ?? '{}') as { filter?: unknown; recents?: unknown } | null;
    return { filter: typeof saved?.filter === 'string' ? saved.filter : OFFER_ALL,
      recents: Array.isArray(saved?.recents) ? saved.recents.filter((id): id is string => typeof id === 'string') : [] };
  } catch (error) {
    console.warn('opencode_picker_read_failed', error);
    return { filter: OFFER_ALL, recents: [] };
  }
}

interface OpenCodePicker { filter: string; recents: string[]; setFilter: (filter: string) => void; record: (id: string) => void }

/** A sessão abriu ou trocou de modelo: só o do OpenCode entra nos recentes. */
export function recordOpenCodeModel(provider: string | null | undefined, model: string | null | undefined) {
  if (provider === 'opencode' && model) useOpenCodePicker.getState().record(model);
}

/** O último filtro e os últimos modelos usados no OpenCode, deste aparelho. */
export const useOpenCodePicker = create<OpenCodePicker>((set, get) => {
  const save = (next: { filter: string; recents: string[] }) => {
    set(next);
    try { prefs.set(KEY, JSON.stringify(next)); } catch (error) { console.warn('opencode_picker_save_failed', error); }
  };
  return {
    ...read(),
    setFilter: (filter) => save({ filter, recents: get().recents }),
    record: (id) => save({ filter: get().filter, recents: [id, ...get().recents.filter((it) => it !== id)].slice(0, MAX_RECENTS) }),
  };
});
