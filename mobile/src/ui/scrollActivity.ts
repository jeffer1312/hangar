const QUIET_MS = 300;
let last = -Infinity;

/** A pessoa está rolando a conversa. */
export function noteScroll(): void {
  last = performance.now();
}

/** Devolve a vez à tela e só volta com a rolagem parada: trabalho que pode esperar não disputa o quadro. */
export async function scrollSettled(): Promise<void> {
  let wait = 0;
  do {
    await new Promise<void>((resolve) => { setTimeout(resolve, wait); });
    wait = QUIET_MS - (performance.now() - last);
  } while (wait > 0);
}
