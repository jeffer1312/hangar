import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, FadeOut, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { relativeTime } from '@hangar/core';
import { AddRootChip, CompactFolderRow, CompactRowSeparator, NewFolderButton, NewFolderForm, RootChip } from '../create/CwdPickerParts';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors } from '../config/colors';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro da `nova-pasta-raiz`, no menu compacto do seletor de pasta: o toque no "+" traz a raiz Clientes já
// aberta; depois Nova pasta abre a linha, o nome é digitado, Criar é apertado e a pasta entra na lista escolhida.
const CYCLE = 8;
const PLUS = 0.9;
const ROOT = 1.5;
const BUTTON = 3;
const FORM = 3.4;
const TYPED = 4;
const CREATE = 5;
const DONE = 5.5;
const STEPS = [PLUS, ROOT, BUTTON, FORM, TYPED, CREATE, DONE];
// Movimento reduzido: a raiz nova aberta e a linha Nova pasta com o nome digitado, as duas peças de uma vez.
const STILL = 4.2;

/** O que a miniatura mostra no instante `t` do roteiro. */
export function frameAt(t: number) {
  return {
    plus: t >= PLUS && t < ROOT,
    clients: t >= ROOT,
    button: t >= BUTTON && t < FORM,
    form: t >= FORM && t < DONE,
    typed: t >= TYPED,
    creating: t >= CREATE && t < DONE,
    created: t >= DONE,
  };
}

// Pasta mexida há tantos segundos: o detalhe da linha usa o mesmo relógio relativo da tela real.
const ago = (seconds: number) => relativeTime(Date.now() / 1000 - seconds);

export function NewFolderRootAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (reduced || !focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [reduced, focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const f = frameAt(useScriptStep(STEPS, CYCLE, STILL, still));
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(160);
  const layout = still ? undefined : LinearTransition.duration(220);

  const c = useSettingsColors();
  const home = m.mobile_news_new_folder_home();
  const clients = m.native_news_new_folder_root();
  const created = m.native_news_new_folder_name();
  const rows = f.clients
    ? [
      ...(f.created ? [{ name: created, git: false, when: ago(5), on: true }] : []),
      { name: m.native_news_new_folder_existing(), git: true, when: ago(3 * 86400), on: false },
    ]
    : [
      { name: m.news_rows_sample_folder(), git: true, when: ago(2 * 3600), on: false },
      { name: m.news_tags_sample_session(), git: true, when: ago(26 * 3600), on: false },
    ];

  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={styles.chips}>
      <RootChip name={home} on={!f.clients} />
      {f.clients ? <Animated.View entering={enter}><RootChip name={clients} on /></Animated.View> : null}
      <Animated.View layout={layout}><AddRootChip open={f.plus} /></Animated.View>
    </View>

    {f.form ? <Animated.View entering={enter} exiting={exit}>
      <NewFolderForm name={f.typed ? created : ''} error="" busy={false} creating={f.creating}
        where={m.native_create_new_folder_where({ pasta: clients })} />
    </Animated.View> : null}

    <View>
      {rows.map((row, i) => <Animated.View key={`${f.clients ? 'c' : 'h'}:${row.name}`} entering={enter} layout={layout}>
        {i > 0 ? <CompactRowSeparator /> : null}
        <CompactFolderRow c={c} name={row.name} selected={row.on} isGit={row.git} when={row.when} />
      </Animated.View>)}
    </View>

    {f.form ? null : <NewFolderButton open={false} minHeight={44} highlighted={f.button} />}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura do quadro mais alto (duas linhas e o botão): o cartão não pula entre os passos.
  stage: {
    minHeight: 236, gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // Mesmo espaço entre as pílulas do menu compacto (cChips).
  chips: { flexDirection: 'row', gap: theme.base.space[1.5] },
}));
