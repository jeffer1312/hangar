import { useRef } from 'react';

/** Movimento de verdade sobre o relógio falso, para o que só existe enquanto anda. Desligado, vale o dublê comum: tudo já no fim. */
export const moving = { on: false };

interface Motion { motion: true; to: number; duration: number; delay: number; done?: (finished: boolean) => void }
const isMotion = (value: unknown): value is Motion => !!value && typeof value === 'object' && 'motion' in value;

/** Como no nativo: outra animação ou `cancelAnimation` para onde está e avisa quem esperava o fim. */
class Shared {
  private from: unknown;
  private motion: Motion | null = null;
  private began = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  constructor(initial: unknown) { this.from = initial; }
  get value(): any {
    if (!this.motion) return this.from;
    const { to, duration, delay } = this.motion;
    const part = Math.min(1, Math.max(0, (Date.now() - this.began - delay) / duration));
    return (this.from as number) + (to - (this.from as number)) * part;
  }
  set value(next: unknown) {
    this.stop(false);
    if (!isMotion(next)) { this.from = next; return; }
    this.motion = next;
    this.began = Date.now();
    this.timer = setTimeout(() => this.stop(true), next.delay + next.duration);
  }
  stop(finished: boolean) {
    if (!this.motion) return;
    const { done } = this.motion;
    this.from = this.value;
    this.motion = null;
    clearTimeout(this.timer);
    done?.(finished);
  }
}

export const withMotion = (original: object): object => ({
  ...original,
  useReducedMotion: () => !moving.on,
  useSharedValue: (initial: unknown) => {
    const ref = useRef<Shared | null>(null);
    return (ref.current ??= new Shared(initial));
  },
  withTiming: (to: number, { duration = 300 }: { duration?: number } = {}, done?: (finished: boolean) => void) =>
    (moving.on ? { motion: true, to, duration, delay: 0, done } satisfies Motion : to),
  withDelay: (delay: number, value: unknown) => (isMotion(value) ? { ...value, delay } : value),
  cancelAnimation: (value: Shared) => value.stop(false),
});
