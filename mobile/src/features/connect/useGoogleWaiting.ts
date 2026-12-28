import { useEffect } from 'react';
import { AppState } from 'react-native';
import { useConnect } from './connectStore';

/** O navegador está com o Google. Voltar ao app sem retorno encerra a espera. */
export function useGoogleWaiting(): boolean {
  const waiting = useConnect((s) => s.googleWaiting);
  useEffect(() => {
    if (!waiting) return;
    const sub = AppState.addEventListener('change', (state) => { if (state === 'active') useConnect.getState().stopWaitingGoogle(); });
    return () => sub.remove();
  }, [waiting]);
  return waiting;
}
