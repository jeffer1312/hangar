type Listener = (serverId: string) => void;

const listeners = new Set<Listener>();

/** Avisa quem mostra o login do agy que a máquina acabou de entrar: a leitura de antes ficou velha. */
export function onAntigravitySignedIn(listener: Listener): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function announceAntigravitySignedIn(serverId: string): void {
  for (const listener of [...listeners]) listener(serverId);
}
