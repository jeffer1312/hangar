import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { PersonCircle } from '../company/OrgPhoto';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

const CYCLE = 6;
// Quando a foto de cada pessoa chega; antes dela, as iniciais.
const ARRIVALS = [1, 1.8, 2.6] as const;
// Quadro parado: todas as fotos.
const STILL = 3;
// Fotos de exemplo: um ponto de cor em PNG, esticado no círculo.
const PHOTOS = [
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP41BMJAARLAdg92Z3LAAAAAElFTkSuQmCC',
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGOIXPYJAANNAfJe3cQcAAAAAElFTkSuQmCC',
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGMoPtMAAAN1AcBwkkNtAAAAAElFTkSuQmCC',
];

export function CompanyPhotosAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [visible, setVisible] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');

  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => setActive(state === 'active'));
    return () => sub.remove();
  }, []);

  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setVisible(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);

  const still = reduced || paused || !active || !focused || !visible;
  const t = useScriptStep(ARRIVALS, CYCLE, STILL, still);
  const arrived = ARRIVALS.filter((at) => t >= at).length;
  const people = [
    { name: m.news_demo_colleague(), role: m.company_role_admin(), online: true },
    { name: m.news_demo_colleague_2(), role: m.company_role_member(), online: true },
    { name: m.news_demo_colleague_3(), role: m.company_role_member(), online: false },
  ];

  return (
    <View
      ref={stage}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width, borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.7) }]}
    >
      {people.map((p, i) => (
        <View key={p.name} style={[styles.row, { borderBottomColor: theme.tokens.border.subtle }]}>
          <View style={[styles.dot, { backgroundColor: p.online ? theme.tokens.status.success : theme.tokens.text.muted }]} />
          <PersonCircle uri={i < arrived ? PHOTOS[i] : null} name={p.name} size={28} />
          <View style={styles.info}>
            <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{p.name}</Text>
            <Text style={[styles.hint, { color: theme.tokens.text.muted }]} numberOfLines={1}>
              {`${p.role} · ${p.online ? m.company_member_online() : m.company_member_offline()}`}
            </Text>
          </View>
        </View>
      ))}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3] },
  row: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], borderBottomWidth: StyleSheet.hairlineWidth },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  info: { flex: 1, minWidth: 0 },
  name: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  hint: { fontSize: theme.base.text.xs },
}));
