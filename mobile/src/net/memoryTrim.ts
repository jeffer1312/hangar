// Registro leve para caches de mídia/HTML se inscreverem só quando carregados, sem puxar módulos nativos no boot.
const trimmers = new Set<() => void>();
// Limpeza mais agressiva (ex.: reduzir o cache de conversas quentes) só quando o sistema avisa falta de memória.
const warningTrimmers = new Set<() => void>();

export function registerMemoryTrimmer(fn: () => void): () => void {
  trimmers.add(fn);
  return () => { trimmers.delete(fn); };
}

export function registerMemoryWarningTrimmer(fn: () => void): () => void {
  warningTrimmers.add(fn);
  return () => { warningTrimmers.delete(fn); };
}

/** Solta caches de mídia e HTML em RAM: no aviso de memória e, no Android, também ao ir para segundo plano. */
export function trimMemoryOnBackground(): Promise<void> {
  for (const trim of trimmers) {
    try { trim(); } catch { /* limpeza de cache nunca interrompe a ida ao segundo plano */ }
  }
  return import('expo-image')
    .then(({ Image }) => Image.clearMemoryCache?.())
    .then(() => undefined, () => undefined);
}

/** Limpeza de emergência no `memoryWarning` do sistema: solta caches extras e reduz conversas inativas. */
export function trimMemoryOnWarning(): Promise<void> {
  for (const trim of warningTrimmers) {
    try { trim(); } catch { /* limpeza de aviso nunca interrompe o handler do sistema */ }
  }
  return trimMemoryOnBackground();
}
