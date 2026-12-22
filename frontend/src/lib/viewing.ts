// A conversa só conta como vista com a aba à vista, a janela em foco e uso recente: aba esquecida aberta não pode segurar
// o aviso do celular.
export const VIEW_IDLE_MS = 10 * 60_000;
const USES = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart'] as const;

/** Chama `show` quando a pessoa passa a ver a conversa ou deixa de ver; a função devolvida encerra e avisa a saída. */
export function watchAttention(show: (visible: boolean) => void): () => void {
  let idle: ReturnType<typeof setTimeout> | undefined;
  let last = 0;
  const sync = () => show(document.visibilityState === 'visible' && document.hasFocus() && Date.now() - last < VIEW_IDLE_MS);
  const used = () => {
    // Movimento do mouse chega a cada quadro: uma vez por segundo basta.
    if (Date.now() - last < 1000) return;
    last = Date.now();
    clearTimeout(idle);
    idle = setTimeout(() => show(false), VIEW_IDLE_MS);
    sync();
  };
  // O foco que volta logo depois de um uso precisa desfazer o `blur` na hora.
  const focused = () => { last = 0; used(); };
  document.addEventListener('visibilitychange', sync);
  window.addEventListener('blur', sync);
  window.addEventListener('focus', focused);
  for (const kind of USES) window.addEventListener(kind, used, { passive: true });
  used();
  return () => {
    clearTimeout(idle);
    document.removeEventListener('visibilitychange', sync);
    window.removeEventListener('blur', sync);
    window.removeEventListener('focus', focused);
    for (const kind of USES) window.removeEventListener(kind, used);
    show(false);
  };
}
