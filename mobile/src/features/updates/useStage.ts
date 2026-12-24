import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, useWindowDimensions, type View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useReducedMotion } from 'react-native-reanimated';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

/** O palco e se a animação fica parada: movimento reduzido, tela coberta ou sem foco, app em segundo plano ou palco fora da tela. */
export function useStage() {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  return { stage, still: reduced || paused || !active || !focused || !inView };
}
