import { useEffect, useRef } from 'react';

// Quem tem na memória algo que o reinício apagaria: folha aberta, formulário, anexo ainda não enviado.
const holds = new Set<object>();

export function holdRestart(owner: object, held: boolean): void {
  if (held) holds.add(owner); else holds.delete(owner);
}

export const restartHeld = () => holds.size > 0;

/** Segura o reinício da atualização enquanto `held` e a tela existir. */
export function useRestartHold(held: boolean): void {
  const owner = useRef({}).current;
  useEffect(() => {
    holdRestart(owner, held);
    return () => holdRestart(owner, false);
  }, [owner, held]);
}
