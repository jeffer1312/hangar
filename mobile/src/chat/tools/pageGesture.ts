import { Linking } from 'react-native';
import { toast } from '../../ui/Toast';

// Gesto do leitor vale por pouco tempo e por um link só: a página não abre endereço sozinha.
const GESTURE_MS = 2000;

// Gasta o toque do leitor: vale por pouco tempo e para uma ação só.
export function takeGesture(touchedAt: { current: number }): boolean {
  const recent = Date.now() - touchedAt.current < GESTURE_MS;
  touchedAt.current = 0;
  return recent;
}

export const showError = (err: unknown) => toast.erro(err instanceof Error ? err.message : String(err));

// Link só logo depois de um toque do leitor, e um por toque: a página não abre endereço sozinha.
export function openPageLink(url: string, touchedAt: { current: number }): void {
  if (takeGesture(touchedAt)) Linking.openURL(url).catch(showError);
}
