import type { ServerBucket } from '@hangar/core';

/** Tempo máximo para liberar tarefas secundárias caso o app abra fora da lista ou com rede fora do ar. */
export const STARTUP_DEFER_FALLBACK_MS = 2_500;
/** Breve folga após a chegada da primeira lista viva para não disputar a pintura inicial da Home. */
export const STARTUP_POST_PAINT_MS = 150;

/**
 * Informa se a primeira carga viva de sessões já assentou (servidor ativo respondeu ou falhou,
 * ou qualquer servidor entregou a primeira lista viva). Snapshots de boot chegam com `loaded: false`.
 */
export function hasFirstSessionsSettled(
  byServer: readonly ServerBucket[] | undefined,
  activeId: string | null,
): boolean {
  if (!byServer?.length) return false;
  if (activeId) {
    const active = byServer.find((bucket) => bucket.server.id === activeId);
    if (active && (active.loaded || active.error !== null)) return true;
  }
  return byServer.some((bucket) => bucket.loaded);
}

/**
 * Adia trabalho secundário de arranque (`loadArrivedNews`, perguntas iniciais, push) até a primeira
 * lista de sessões chegar (com folga pós-pintura) ou até o prazo de segurança expirar.
 */
export function scheduleAfterFirstSessions(options: {
  getState: () => { byServer?: readonly ServerBucket[] };
  subscribe: (listener: (state: { byServer?: readonly ServerBucket[] }) => void) => () => void;
  getActiveId: () => string | null;
  onReady: () => void;
  postPaintMs?: number;
  fallbackMs?: number;
}): () => void {
  const {
    getState,
    subscribe,
    getActiveId,
    onReady,
    postPaintMs = STARTUP_POST_PAINT_MS,
    fallbackMs = STARTUP_DEFER_FALLBACK_MS,
  } = options;

  let done = false;
  let postPaintTimer: ReturnType<typeof setTimeout> | undefined;
  let fallbackTimer: ReturnType<typeof setTimeout> | undefined;
  let unsub: (() => void) | undefined;

  const cleanup = () => {
    unsub?.();
    unsub = undefined;
    if (postPaintTimer !== undefined) {
      clearTimeout(postPaintTimer);
      postPaintTimer = undefined;
    }
    if (fallbackTimer !== undefined) {
      clearTimeout(fallbackTimer);
      fallbackTimer = undefined;
    }
  };

  const finish = () => {
    if (done) return;
    done = true;
    cleanup();
    onReady();
  };

  const onSettled = () => {
    if (done || postPaintTimer !== undefined) return;
    unsub?.();
    unsub = undefined;
    if (postPaintMs <= 0) {
      finish();
      return;
    }
    postPaintTimer = setTimeout(finish, postPaintMs);
  };

  if (hasFirstSessionsSettled(getState().byServer, getActiveId())) {
    onSettled();
  } else {
    unsub = subscribe((state) => {
      if (hasFirstSessionsSettled(state.byServer, getActiveId())) onSettled();
    });
    fallbackTimer = setTimeout(finish, fallbackMs);
  }

  return () => {
    done = true;
    cleanup();
  };
}
