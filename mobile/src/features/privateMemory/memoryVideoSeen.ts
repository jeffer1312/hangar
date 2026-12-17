import { create } from 'zustand';
import { prefs } from '../../stores/prefs';

const KEY = 'memory.videoSeen';

const readSeen = () => { try { return prefs.getBoolean(KEY) === true; } catch { return false; } };

/** O vídeo do "Como funciona" já aberto neste aparelho: o cartão grande vira o botão compacto. */
export const useMemoryVideoSeen = create<{ seen: boolean; markSeen: () => void }>((set, get) => ({
  seen: readSeen(),
  markSeen() {
    if (get().seen) return;
    // Sem armazenamento, vale até fechar o app.
    try { prefs.set(KEY, true); } catch (e) { console.warn('memory video seen not saved', e); }
    set({ seen: true });
  },
}));
