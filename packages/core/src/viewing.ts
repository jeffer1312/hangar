// Conversa à vista: diz ao servidor da sessão que a pessoa está com ela aberta neste aparelho. O servidor não avisa no
// celular o pedido que ela já está vendo, e a sessão sabe se pode mostrar algo ao vivo.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

/** O servidor esquece o aparelho calado por 75 s. */
export const VIEWING_EVERY_MS = 30_000;

type Send = (body: { device: string; session: string | null; leaving?: true }) => Promise<unknown>;

/** Liga e desliga o aviso conforme a conversa aparece e some da tela; `false` ao desmontar. */
export function viewingToggle(server: Server, session: string): (visible: boolean) => void {
  let stop: (() => void) | undefined;
  return (visible) => {
    if (visible) stop ??= startViewing(server, session);
    else { stop?.(); stop = undefined; }
  };
}

/** Avisa agora e a cada 30 s até a função devolvida ser chamada, que avisa a saída. */
export function startViewing(server: Server, session: string, send: Send = (body) =>
  apiFetchForServer(server, '/api/presence/viewing', { method: 'POST', body: JSON.stringify(body) })): () => void {
  const device = `view-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
  // Servidor anterior ao recurso ou sem permissão recusa sempre: para de insistir. Queda de rede tenta no próximo.
  const refused = (e: unknown) => { if ([403, 404, 405].includes((e as { status?: number })?.status ?? 0)) clearInterval(timer); };
  let last: Promise<unknown> = Promise.resolve();
  const beat = () => { last = send({ device, session }).catch(refused); };
  const timer = setInterval(beat, VIEWING_EVERY_MS);
  beat();
  return () => {
    clearInterval(timer);
    // Depois do aviso em voo: chegando antes dele, a conversa voltaria a constar como à vista.
    void last.then(() => send({ device, session: null, leaving: true })).catch(() => { /* o prazo do servidor cobre a saída perdida */ });
  };
}
