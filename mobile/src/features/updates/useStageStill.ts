import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, useWindowDimensions, type View } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useReducedMotion } from 'react-native-reanimated';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

/** O palco de uma animação e se ela fica parada: movimento reduzido, app ou tela fora de foco, ou o palco fora da vista. */
export function useStageStill() {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const focused = useIsFocused();
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  return { stage, still: reduced || paused || !active || !focused || !visible };
}
