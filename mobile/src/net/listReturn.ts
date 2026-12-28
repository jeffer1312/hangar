import { AppState } from 'react-native';
import { registrarDiag } from '@hangar/core';
import { memoryFields } from './appMemory';
import { watchUiFrames } from './uiRuntime';

// Quanto demora sair da conversa e a lista ficar pronta, com a memória do app nessa hora.
export const WATCH_MS = 1500;
const JS_TICK_MS = 50;
const SLOW_MS = 700;
// Depois de um congelamento longo, a vigia acaba antes de o React focar a lista: a medida espera por ela.
const FOCUS_GRACE_MS = 1000;

interface Return { started: number; focused: boolean; shown: number | null; uiWorst: number | null; jsWorst: number; stop: () => void }
let current: Return | null = null;

function drop(mine: Return): void {
  mine.stop();
  if (current === mine) current = null;
}

/** Só com a lista desenhada e a vigia encerrada; a que falta por último chama. */
function finish(mine: Return): void {
  const { shown, uiWorst, jsWorst } = mine;
  if (current !== mine || shown === null || uiWorst === null) return;
  drop(mine);
  void memoryFields().then((memory) => registrarDiag({
    ...memory, evento: 'lista.returned', nivel: Math.max(shown, uiWorst) >= SLOW_MS ? 'aviso' : 'ok',
    ms: shown, freeze_ms: uiWorst, detalhe: `ui=${uiWorst} js=${jsWorst} ${memory.detalhe}`,
  }));
}

/** A conversa começou a sair da tela. */
export function chatLeaving(event: { data: { action: { type: string } } }): void {
  if (current) drop(current);
  // `POP` é o gesto nativo de voltar: ele só avisa depois da transição, e a medida sairia curta.
  if (AppState.currentState !== 'active' || event.data.action.type === 'POP') return;
  const started = Date.now();
  let last = started;
  const ticker = setInterval(() => {
    const now = Date.now();
    mine.jsWorst = Math.max(mine.jsWorst, now - last - JS_TICK_MS);
    last = now;
  }, JS_TICK_MS);
  // Fora da tela os quadros param, e a ausência viraria um congelamento de minutos.
  const app = AppState.addEventListener('change', () => drop(mine));
  const mine: Return = { started, focused: false, shown: null, uiWorst: null, jsWorst: 0, stop: () => { clearInterval(ticker); app.remove(); } };
  current = mine;
  watchUiFrames(WATCH_MS, (uiWorst) => {
    mine.uiWorst = uiWorst;
    finish(mine);
    // Saiu da conversa para outra tela: a lista não vem.
    setTimeout(() => { if (!mine.focused) drop(mine); }, FOCUS_GRACE_MS);
  });
}

/** A lista voltou a ser a tela da frente: conta até o segundo quadro, quando ela já foi desenhada. */
export function listFocused(): void {
  const mine = current;
  if (!mine) return;
  mine.focused = true;
  requestAnimationFrame(() => requestAnimationFrame(() => {
    mine.shown ??= Date.now() - mine.started;
    finish(mine);
  }));
}
