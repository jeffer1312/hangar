// Fora do diag.ts: stores e transporte seguram envios sem puxar expo-updates/expo-constants.
export const DIAG_HOLD_GRACE_MS = 750;

let holdUntil = 0;
let holdTimer: ReturnType<typeof setTimeout> | undefined;
let flushListener: (() => void) | null = null;

export function setDiagHoldFlushListener(listener: (() => void) | null): void {
  flushListener = listener;
}

function scheduleFlush(): void {
  const remaining = holdUntil - Date.now();
  if (remaining <= 0) {
    holdTimer = undefined;
    holdUntil = 0;
    flushListener?.();
    return;
  }
  holdTimer = setTimeout(scheduleFlush, remaining);
}

/**
 * Segura envios de diagnóstico e telemetria durante janelas críticas (abertura de chat ou
 * reconexão inicial da lista), soltando o que ficou pendente ao fim da janela de graça.
 */
export function holdDiagUploads(ms: number = DIAG_HOLD_GRACE_MS): void {
  const duration = Math.max(0, ms);
  if (duration === 0) return;
  const until = Date.now() + duration;
  if (until <= holdUntil && holdTimer !== undefined) return;
  holdUntil = Math.max(holdUntil, until);
  if (holdTimer !== undefined) clearTimeout(holdTimer);
  holdTimer = setTimeout(scheduleFlush, Math.max(0, holdUntil - Date.now()));
}

/** Encerra a janela de graça imediatamente e drena pendências (ex.: saída para segundo plano). */
export function releaseDiagHold(): void {
  if (holdTimer !== undefined) {
    clearTimeout(holdTimer);
    holdTimer = undefined;
  }
  holdUntil = 0;
  flushListener?.();
}

export function isDiagUploadHeld(): boolean {
  return Date.now() < holdUntil;
}

export function _resetDiagHoldForTests(): void {
  if (holdTimer !== undefined) {
    clearTimeout(holdTimer);
    holdTimer = undefined;
  }
  holdUntil = 0;
}
