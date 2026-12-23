import { formatCountdown, intlLocale } from '@hangar/core';

/** As mesmas velocidades do computador (`desktop-native/src/video/mod.rs`). */
export const RATES = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2] as const;
export const SKIP_S = 10;

/** "1,5x" em português, "1.5x" em inglês. */
export const rateLabel = (rate: number) => `${rate.toLocaleString(intlLocale())}x`;

/** "0:48" ou "1:02:03"; sem número (ainda carregando, transmissão ao vivo) é "0:00". */
export function videoClock(seconds: number): string {
  const s = Number.isFinite(seconds) && seconds > 0 ? Math.floor(seconds) : 0;
  const hours = Math.floor(s / 3600);
  return hours ? `${hours}:${formatCountdown(s % 3600).padStart(5, '0')}` : formatCountdown(s);
}

/** Posição (s) de um toque em `x` numa barra de `width`, presa às pontas. */
export function barPosition(x: number, width: number, duration: number): number {
  return width > 0 ? Math.min(1, Math.max(0, x / width)) * duration : 0;
}
