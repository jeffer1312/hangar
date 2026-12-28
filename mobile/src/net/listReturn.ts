import { AppState } from 'react-native';
import { registrarDiag } from '@hangar/core';
import { memoryFields } from './appMemory';
import { watchUiFrames } from './uiRuntime';

// Quanto demora sair da conversa e a lista ficar pronta, com a memória do app nessa hora.
const WATCH_MS = 1500;
const JS_TICK_MS = 50;
const SLOW_MS = 700;
let current: { started: number; shown: number | null } | null = null;

/** A conversa começou a sair da tela. */
export function chatLeaving(): void {
  // Sair do app ou trocar de conversa no meio não é volta para a lista.
  if (AppState.currentState !== 'active') return;
  const mine: NonNullable<typeof current> = { started: Date.now(), shown: null };
  current = mine;
  let jsWorst = 0;
  let last = mine.started;
  const ticker = setInterval(() => {
    const now = Date.now();
    jsWorst = Math.max(jsWorst, now - last - JS_TICK_MS);
    last = now;
  }, JS_TICK_MS);
  watchUiFrames(WATCH_MS, (uiWorst) => {
    clearInterval(ticker);
    if (current !== mine) return;
    current = null;
    const { shown } = mine;
    if (shown === null || AppState.currentState !== 'active') return;
    void memoryFields().then((memory) => registrarDiag({
      ...memory, evento: 'lista.returned', nivel: Math.max(shown, uiWorst) >= SLOW_MS ? 'aviso' : 'ok',
      ms: shown, freeze_ms: uiWorst, detalhe: `ui=${uiWorst} js=${jsWorst} ${memory.detalhe}`,
    }));
  });
}

/** A lista voltou a ser a tela da frente: conta até o segundo quadro, quando ela já foi desenhada. */
export function listFocused(): void {
  const mine = current;
  if (!mine) return;
  requestAnimationFrame(() => requestAnimationFrame(() => { mine.shown ??= Date.now() - mine.started; }));
}
