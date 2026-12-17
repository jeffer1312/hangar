import { create } from 'zustand';
import { prefs } from '../../stores/prefs';

/** O vídeo do "Como funciona" guardado em `key` já aberto neste aparelho: o cartão grande vira o botão compacto. */
export function videoSeenStore(key: string) {
  const readSeen = () => { try { return prefs.getBoolean(key) === true; } catch (e) { console.warn('video seen not read', key, e); return false; } };
  return create<{ seen: boolean; markSeen: () => void }>((set, get) => ({
    seen: readSeen(),
    markSeen() {
      if (get().seen) return;
      // Sem armazenamento, vale até fechar o app.
      try { prefs.set(key, true); } catch (e) { console.warn('video seen not saved', key, e); }
      set({ seen: true });
    },
  }));
}

export const useMemoryVideoSeen = videoSeenStore('memory.videoSeen');
/** O do Assistente: a novidade e Configurações › Assistente marcam o mesmo. */
export const useAssistantVideoSeen = videoSeenStore('assistant.videoSeen');
