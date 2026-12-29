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

/** Se o elemento está à vista na lista que rola: `ref` e `onLayout` vão nele. Com `active = false`, não mede nem agenda timer. */
export function useOnScreen(active = true) {
  const ref = useRef<View>(null);
  const watch = useContext(ScrollWatch);
  const { width: screenW, height: screenH } = useWindowDimensions();
  const [visible, setVisible] = useState(true);
  // Pelo menos 15% à vista em ambos os eixos (cobre listas verticais e barras horizontais). Antes do primeiro layout não há medida.
  const measure = useCallback(() => ref.current?.measureInWindow?.((x, y, w, h) => {
    if (w > 0 && h > 0) {
      const visX = Math.min(x + w, screenW) - Math.max(x, 0) >= Math.min(w, screenW) * 0.15;
      const visY = Math.min(y + h, screenH) - Math.max(y, 0) >= Math.min(h, screenH) * 0.15;
      setVisible(visX && visY);
    }
  }), [screenW, screenH]);
  useEffect(() => {
    if (!active || !watch) return;
    measure();
    return watch.subscribe(measure);
  }, [active, watch, measure]);
  useEffect(() => {
    if (!active || !watch || visible) return;
    const timer = setInterval(measure, HIDDEN_CHECK_MS);
    return () => clearInterval(timer);
  }, [active, watch, visible, measure]);
  return { ref, onLayout: active && watch ? measure : undefined, visible: !active || !watch || visible };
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
