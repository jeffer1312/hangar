// Geometria do mostrador de 24 h. Roda na thread de UI durante o arraste: as contas do core não são worklets.
import { NIGHT_MAX_MIN, NIGHT_STEP_MIN } from '@hangar/core';

export const DAY_MIN = 24 * 60;
/** Lado do desenho; o tamanho na tela escala por ele. */
export const DIAL_BOX = 230;
export const DIAL_CENTER = DIAL_BOX / 2;
export const DIAL_RADIUS = 94;

/** Minutos de `from` até `to`, sempre para a frente. */
export function minutesAhead(from: number, to: number): number {
  'worklet';
  return (((to - from) % DAY_MIN) + DAY_MIN) % DAY_MIN;
}

/** Minutos de agora até o ponto tocado, de 5 em 5 no relógio e presos entre o mínimo e as 12 h. */
export function dialSpan(dx: number, dy: number, now: number): number {
  'worklet';
  const turn = (Math.atan2(dx, -dy) / (2 * Math.PI) + 1) % 1;
  const span = minutesAhead(now, Math.round((turn * DAY_MIN) / NIGHT_STEP_MIN) * NIGHT_STEP_MIN);
  const first = Math.ceil((now + NIGHT_STEP_MIN * 2) / NIGHT_STEP_MIN) * NIGHT_STEP_MIN - now;
  const last = Math.floor((now + NIGHT_MAX_MIN - NIGHT_STEP_MIN) / NIGHT_STEP_MIN) * NIGHT_STEP_MIN - now;
  // Do lado do começo o dedo para no mínimo; do outro, no máximo.
  if (span < first || span > (DAY_MIN + NIGHT_MAX_MIN) / 2) return first;
  return Math.min(span, last);
}

/** Ponto do trilho numa fração da volta: meia-noite em cima, sentido do relógio. */
export function dialPoint(turn: number, center: number, radius: number): { x: number; y: number } {
  'worklet';
  const angle = turn * 2 * Math.PI;
  return { x: center + radius * Math.sin(angle), y: center - radius * Math.cos(angle) };
}

/** Arco SVG de `from` por `sweep` voltas; volta inteira não fecha em si mesma, que some no SVG. */
export function turnArc(from: number, sweep: number, center: number, radius: number): string {
  'worklet';
  const span = Math.min(0.9999, Math.max(0.0001, sweep));
  const a = dialPoint(from, center, radius);
  const b = dialPoint(from + span, center, radius);
  return `M${a.x} ${a.y}A${radius} ${radius} 0 ${span > 0.5 ? 1 : 0} 1 ${b.x} ${b.y}`;
}
