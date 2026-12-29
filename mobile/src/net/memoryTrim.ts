// Registro leve para caches de mídia/HTML se inscreverem só quando carregados, sem puxar módulos nativos no boot.
const trimmers = new Set<() => void>();

export function registerMemoryTrimmer(fn: () => void): () => void {
  trimmers.add(fn);
  return () => { trimmers.delete(fn); };
}

/** Solta caches de mídia e HTML em RAM ao ir para segundo plano para diminuir a pressão do Jetsam no iOS. */
export function trimMemoryOnBackground(): Promise<void> {
  for (const trim of trimmers) {
    try { trim(); } catch { /* limpeza de cache nunca interrompe a ida ao segundo plano */ }
  }
  return import('expo-image')
    .then(({ Image }) => Image.clearMemoryCache?.())
    .then(() => undefined, () => undefined);
}
