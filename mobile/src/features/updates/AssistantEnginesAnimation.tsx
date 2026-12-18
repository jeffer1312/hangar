import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useReducedMotion } from 'react-native-reanimated';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import * as m from '@hangar/core/src/paraglide/messages';
import { EngineRowView, ModelPill, type EngineChip } from '../assistant/EnginesCard';
import { usePalette } from '../assistant/AssistantPageParts';
import { useScriptStep } from './scriptStep';
import { SPACE } from '../../theme/scale';

// Roteiro do `assistente-motores`: a Claude sem login é pulada e a rodada roda no Codex, o próximo da lista.
const CYCLE = 7;
const REFUSED = 1.6;
const NEXT = 2.4;
const DONE = 4.4;
const STEPS = [REFUSED, NEXT, DONE];
// Movimento reduzido: o fim do roteiro.
const STILL = DONE;
const BRAND = { claude: '#d97757', codex: '#10a37f' } as const;

export function AssistantEnginesAnimation({ width }: { width: number }) {
  const p = usePalette();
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
  // Fora da tela, com a gaveta fechada ou o app no fundo, o roteiro para.
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced || paused || !active || !focused || !inView);
  const current = t >= NEXT ? 'codex' : 'claude';
  const standard = m.assistant_engines_default();
  const rows: { provider: 'claude' | 'codex' | 'antigravity'; model: string; chip: EngineChip }[] = [
    { provider: 'claude', model: 'Sonnet', chip: t >= REFUSED ? { text: m.assistant_engines_signed_out(), color: p.danger } : null },
    { provider: 'codex', model: m.assistant_engines_model_default(), chip: t >= DONE ? { text: m.news_engines_ran(), color: p.ok } : null },
    { provider: 'antigravity', model: m.assistant_engines_model_default(), chip: { text: m.assistant_engines_cards(), color: p.acc2 } },
  ];
  return <View ref={stage} collapsable={false} style={{ width, gap: SPACE[2] }} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {rows.slice(0, width < 320 ? 2 : 3).map((row, i) =>
      <View key={row.provider} style={{ opacity: i === 0 && t >= REFUSED ? 0.7 : 1 }}>
        <EngineRowView index={i} provider={row.provider} account={standard} model={<ModelPill text={row.model} />} chip={row.chip}
          glow={row.provider === current ? BRAND[current] : null} />
      </View>)}
  </View>;
}
