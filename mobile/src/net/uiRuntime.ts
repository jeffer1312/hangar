import { scheduleOnRN, scheduleOnUI } from 'react-native-worklets';

/** O maior intervalo entre dois quadros da thread de UI no período: é o congelamento que a pessoa vê. */
export function watchUiFrames(period: number, done: (worst: number) => void): void {
  scheduleOnUI(() => {
    'worklet';
    const started = performance.now();
    let last = started;
    let worst = 0;
    const tick = () => {
      const now = performance.now();
      worst = Math.max(worst, now - last);
      last = now;
      if (now - started < period) requestAnimationFrame(tick);
      else scheduleOnRN(done, Math.round(worst));
    };
    requestAnimationFrame(tick);
  });
}

/**
 * Coleta o lixo da thread de UI. As animações da tela fechada ficam nela como objetos pequenos que seguram a
 * árvore nativa inteira, e o Hermes, que só conta o tamanho deles, demora a coletar (reanimated#11501).
 */
function collectUiGarbage(): void {
  scheduleOnUI(() => {
    'worklet';
    (globalThis as { gc?: () => void }).gc?.();
  });
}

// Bem depois da transição e da vigia da volta para a lista (`WATCH_MS`): a pausa da coleta contaria como congelamento.
const COLLECT_AFTER_MS = 3000;
let pendingCollect: ReturnType<typeof setTimeout> | undefined;

/** Uma tela saiu da pilha. Várias saídas seguidas viram uma coleta só. */
export function screenRemoved(): void {
  clearTimeout(pendingCollect);
  pendingCollect = setTimeout(collectUiGarbage, COLLECT_AFTER_MS);
}
