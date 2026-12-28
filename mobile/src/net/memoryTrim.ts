import { Image } from 'expo-image';
import { clearMermaidCache } from '@hangar/core';
import { clearVideoThumbCache } from '../features/attachments/videoThumb';
import { clearPageDocumentCache } from '../chat/tools/pageDocument';

/** Solta caches de mídia e HTML em RAM ao ir para segundo plano para diminuir a pressão do Jetsam no iOS. */
export function trimMemoryOnBackground(): void {
  void (Image as { clearMemoryCache?: () => Promise<boolean> }).clearMemoryCache?.().catch(() => {});
  clearVideoThumbCache();
  clearMermaidCache();
  clearPageDocumentCache();
}
