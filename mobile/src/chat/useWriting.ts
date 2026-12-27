import { useCallback, useEffect, useRef, useState } from 'react';
import { Keyboard } from 'react-native';

const FOCUS_MOVE_MS = 200;

/**
 * Se a pessoa está escrevendo no campo: só então as sugestões cobrem a conversa. Quem fecha é o teclado da tela, ou outro
 * campo que ficou com ele: com mouse e teclado físico, escolher uma linha tira o foco daqui antes do clique. No Android o
 * voltar fecha o teclado e deixa o foco, e reabri-lo não avisa o campo.
 */
export function useWriting(): [writing: boolean, setAtField: (at: boolean) => void] {
  const [writing, setWriting] = useState(false);
  const atField = useRef(false);
  const leaving = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    const subs = [
      Keyboard.addListener('keyboardDidHide', () => setWriting(false)),
      Keyboard.addListener('keyboardDidShow', () => setWriting(atField.current)),
    ];
    return () => { clearTimeout(leaving.current); subs.forEach((sub) => sub.remove()); };
  }, []);
  const setAtField = useCallback((at: boolean) => {
    atField.current = at;
    clearTimeout(leaving.current);
    if (at) setWriting(true);
    else leaving.current = setTimeout(() => { if (Keyboard.isVisible()) setWriting(false); }, FOCUS_MOVE_MS);
  }, []);
  return [writing, setAtField];
}
