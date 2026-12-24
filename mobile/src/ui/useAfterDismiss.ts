import { useRef } from 'react';

/** Fecha a folha e só então age: o iOS não apresenta outra tela enquanto esta sai. `flush` vai no `onDismiss`. */
export function useAfterDismiss(close: () => void) {
  const next = useRef<(() => void) | null>(null);
  return {
    leave: (action: () => void) => { next.current = action; close(); },
    flush: () => { const action = next.current; next.current = null; action?.(); },
  };
}
