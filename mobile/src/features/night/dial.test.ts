import { describe, expect, it } from 'vitest';
import { minuteOfDay, nightEnd } from '@hangar/core';
import { DAY_MIN, dialPoint, dialSpan, minutesAhead, turnArc } from './dial';

/** O ponto do anel num minuto do dia, a partir do centro. */
const touch = (minute: number) => dialPoint(minute / DAY_MIN, 0, 94);
const span = (minute: number, now: number) => { const at = touch(minute); return dialSpan(at.x, at.y, now); };

describe('mostrador', () => {
  it('meia-noite fica em cima e o relógio anda para a direita', () => {
    expect(dialPoint(0, 100, 50).y).toBeCloseTo(50);
    expect(dialPoint(0.25, 100, 50).x).toBeCloseTo(150);
    expect(dialPoint(0.5, 100, 50).y).toBeCloseTo(150);
  });

  it('o tempo até o fim passa pela meia-noite', () => {
    expect(minutesAhead(23 * 60 + 40, 6 * 60)).toBe(380);
    expect(minutesAhead(6 * 60, 6 * 60)).toBe(0);
  });

  it('o toque cai no passo de 5 minutos do relógio, mesmo com o minuto de agora quebrado', () => {
    const now = 23 * 60 + 42;
    expect((now + span(6 * 60 + 2, now)) % DAY_MIN).toBe(6 * 60);
  });

  it('do lado do começo para no mínimo; do outro, antes das 12 h', () => {
    const now = 23 * 60 + 40;
    expect(span(23 * 60, now)).toBe(10);
    expect(span(15 * 60, now)).toBe(12 * 60 - 5);
  });

  it('a hora que a ponta mostra é a que o pedido leva', () => {
    for (const now of [0, 7 * 60 + 3, 12 * 60, 23 * 60 + 59]) {
      const clock = new Date(2026, 5, 10, Math.floor(now / 60), now % 60);
      for (let minute = 0; minute < DAY_MIN; minute += 35) {
        const shown = (now + span(minute, now)) % DAY_MIN;
        expect(minuteOfDay(nightEnd(clock, shown))).toBe(shown);
      }
    }
  });

  it('arco de mais de meia volta pega o caminho longo e a volta inteira não some', () => {
    const flag = (sweep: number) => turnArc(0, sweep, 100, 50).split(' ')[4];
    expect(flag(0.25)).toBe('0');
    expect(flag(0.75)).toBe('1');
    const [, end] = turnArc(0, 1, 100, 50).split(' 1 1 ');
    expect(end).not.toBe('100 50');
  });
});
