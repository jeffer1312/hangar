import { Platform } from 'react-native';
import { registrarDiag } from '@hangar/core';

// O sistema não diz por que o arrasto de voltar não andou: aqui ficam só os sinais que chegam ao JS, uma linha por arrasto.
export const SETTLE_MS = 1500;
// Começou e não terminou: a volta presa também precisa aparecer. O dedo parado além disto sai igual, e o JS não os separa.
export const STUCK_MS = 5000;
// O iOS cancela o toque quando a volta (ou outro gesto) assume, e a partir daí o app não vê mais o dedo andar.
const MIN_DX = { end: 40, cancel: 4 };

interface Point { pageX: number; pageY: number }
interface Drag {
  startedAt: number; from: Point; dx: number; dy: number;
  /** Tempo desde que a lista parou de deslizar: 0 com ela em movimento, `null` se não deslizou nesta conversa. */
  still: number | null;
  scrolled: boolean; back: 'none' | 'started' | 'cancelled' | 'done';
  end?: 'end' | 'cancel'; ms: number; timer?: ReturnType<typeof setTimeout>;
}

let drag: Drag | null = null;
let gliding = false;
let stoppedAt: number | null = null;

function finish(): void {
  const mine = drag;
  drag = null;
  if (!mine?.end) return;
  clearTimeout(mine.timer);
  const toTheRight = mine.dx >= MIN_DX[mine.end] && mine.dx > Math.abs(mine.dy);
  if (!toTheRight && mine.back === 'none') return;
  registrarDiag({
    evento: 'chat.back_gesture', local_only: true, nivel: mine.back === 'done' ? 'ok' : 'aviso', tela: 'chat', ms: mine.ms,
    detalhe: `back=${mine.back} touch=${mine.end} scroll=${mine.scrolled ? 1 : 0} still=${mine.still ?? 'never'} x0=${Math.round(mine.from.pageX)} y0=${Math.round(mine.from.pageY)} dx=${Math.round(mine.dx)} dy=${Math.round(mine.dy)}`,
  });
}

function lifted(end: 'end' | 'cancel'): void {
  if (!drag || drag.end) return;
  drag.end = end;
  drag.ms = Date.now() - drag.startedAt;
  if (drag.back === 'cancelled' || drag.back === 'done') finish();
  else drag.timer = setTimeout(finish, drag.back === 'started' ? STUCK_MS : SETTLE_MS);
}

type TouchEvent = { nativeEvent: Point & { touches: readonly unknown[] } };
/** Vazio onde não há volta arrastando de qualquer ponto: ela nasceu no iOS 26. */
export const backGestureTouch = Platform.OS !== 'ios' || parseInt(String(Platform.Version), 10) < 26 ? {} : {
  onTouchStart: ({ nativeEvent }: TouchEvent) => {
    // Outro dedo durante a volta: o fim que vem é o dela.
    if (drag?.back === 'started') return;
    finish();
    // Dois dedos não são o gesto de voltar.
    if (nativeEvent.touches.length > 1) return;
    const now = Date.now();
    drag = {
      startedAt: now, from: { pageX: nativeEvent.pageX, pageY: nativeEvent.pageY }, dx: 0, dy: 0, ms: 0,
      still: gliding ? 0 : stoppedAt === null ? null : now - stoppedAt, scrolled: false, back: 'none',
    };
  },
  onTouchMove: ({ nativeEvent }: TouchEvent) => {
    if (!drag || drag.end) return;
    drag.dx = nativeEvent.pageX - drag.from.pageX;
    drag.dy = nativeEvent.pageY - drag.from.pageY;
  },
  // Na captura: o link segura o fim do toque para ele.
  onTouchEndCapture: () => lifted('end'),
  onTouchCancel: () => lifted('cancel'),
};

/** A lista passou a seguir o dedo; o iOS pode cancelar o toque pela volta e entregá-lo a ela logo depois. */
export function backGestureListDragged(): void { if (drag && drag.end !== 'end') drag.scrolled = true; }

export function backGestureListGliding(now: boolean): void {
  if (gliding && !now) stoppedAt = Date.now();
  gliding = now;
}

/** Conversa que entra ou sai: o deslize da anterior não conta. */
export function backGestureStill(): void {
  gliding = false;
  stoppedAt = null;
}

export function backGestureTransition(step: 'started' | 'cancelled' | 'done'): void {
  if (!drag || (step !== 'started' && drag.back !== 'started')) return;
  drag.back = step;
  if (!drag.end) return;
  if (step !== 'started') return finish();
  clearTimeout(drag.timer);
  drag.timer = setTimeout(finish, STUCK_MS);
}

export function _resetBackGestureForTests(): void {
  clearTimeout(drag?.timer);
  drag = null;
  backGestureStill();
}
