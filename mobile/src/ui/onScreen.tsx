import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { View, useWindowDimensions } from 'react-native';
import { WorkingMarkPaused } from './WorkingMark';

/** A lista que rola avisa cada passo; quem anima mede se continua à vista. Sem quem avise, ele se dá por visível. */
export const ScrollWatch = createContext<{ subscribe: (check: () => void) => () => void } | null>(null);

export function useScrollWatch() {
  const subs = useRef(new Set<() => void>());
  const value = useMemo(() => ({
    subscribe(check: () => void) { subs.current.add(check); return () => { subs.current.delete(check); }; },
  }), []);
  const onScroll = useCallback(() => { subs.current.forEach((check) => check()); }, []);
  return { value, onScroll };
}

// Escondido, confere de novo sozinho: o conteúdo pode voltar à vista sem rolagem.
const HIDDEN_CHECK_MS = 1000;

/** Se o elemento está à vista na lista que rola: `ref` e `onLayout` vão nele. */
export function useOnScreen() {
  const ref = useRef<View>(null);
  const watch = useContext(ScrollWatch);
  const { height: screen } = useWindowDimensions();
  const [visible, setVisible] = useState(true);
  // Pelo menos 15% à vista, dele ou da tela quando ele é mais alto que ela. Antes do primeiro layout não há medida: continua como estava.
  const measure = useCallback(() => ref.current?.measureInWindow((_x, y, _w, h) => {
    if (h > 0) setVisible(Math.min(y + h, screen) - Math.max(y, 0) >= Math.min(h, screen) * 0.15);
  }), [screen]);
  useEffect(() => (watch ? watch.subscribe(measure) : undefined), [watch, measure]);
  useEffect(() => {
    if (visible) return;
    const timer = setInterval(measure, HIDDEN_CHECK_MS);
    return () => clearInterval(timer);
  }, [visible, measure]);
  return { ref, onLayout: watch ? measure : undefined, visible };
}

/** Para as animações de dentro enquanto elas estão fora da vista na lista que rola. */
export function PauseOffScreen({ children }: { children: ReactNode }) {
  const { ref, onLayout, visible } = useOnScreen();
  const paused = useContext(WorkingMarkPaused);
  // `collapsable`: sem isto o Android tira da árvore a view sem estilo, e não há o que medir.
  return <View ref={ref} onLayout={onLayout} collapsable={false}>
    <WorkingMarkPaused.Provider value={paused || !visible}>{children}</WorkingMarkPaused.Provider>
  </View>;
}
