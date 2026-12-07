import { useContext, useEffect, useRef, useState } from 'react';
import { AppState, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import type { AntigravityAccount } from '@hangar/core';
import { RowGroup, SettingRow } from '../create/SettingRow';
import { AgyExtraHint, antigravityAccountActions } from '../create/AgyAccountChoice';
import { antigravityAccountLabel } from '../accounts/antigravity';
import { SettingsList } from '../../ui/SettingsList';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `antigravity-outra-conta`: o menu da conta do Google abre, a conta adicional é tocada, o menu
// fecha e o modo passa a sem terminal, com a linha que explica.
const OPEN = 1.2;
const PICK = 2.6;
const CLOSE = 3.4;
const CYCLE = 6;
const STEPS = [OPEN, PICK, CLOSE];
// Movimento reduzido: a conta adicional escolhida, sem terminal e com a linha.
const STILL = 5;
// Largura de telefone, reduzida ao cartão: as linhas têm o espaço que têm no formulário.
const WIDTH = 380;
const noop = () => {};

export type ExtraAccountFrame = { open: boolean; picked: boolean; extra: boolean };

export function frameAt(t: number): ExtraAccountFrame {
  return { open: t >= OPEN && t < CLOSE, picked: t >= PICK, extra: t >= CLOSE };
}

const account = (id: string, padrao: boolean): AntigravityAccount =>
  ({ id, padrao, pasta: '', credencial: '', logado: true, termos_aceitos: true, em_uso: false });

export function AntigravityExtraAccountAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const [inView, setInView] = useState(false);
  const [innerHeight, setInnerHeight] = useState(0);
  const [active, setActive] = useState(AppState.currentState === 'active');
  useEffect(() => { const sub = AppState.addEventListener('change', (state) => setActive(state === 'active')); return () => sub.remove(); }, []);
  useEffect(() => {
    if (!focused || !active || paused) return;
    const check = () => stage.current?.measureInWindow((_x, y, _w, height) => setInView(height > 0 && y < window.height && y + height > 0));
    check();
    const timer = setInterval(check, 500);
    return () => clearInterval(timer);
  }, [focused, active, paused, window.height]);
  const still = reduced || paused || !active || !focused || !inView;
  const { open, picked, extra } = frameAt(useScriptStep(STEPS, CYCLE, STILL, still));
  const accounts = [account('default', true), account(m.mobile_news_agy_extra_sample(), false)];
  const chosen = accounts[extra ? 1 : 0];
  const actions = antigravityAccountActions(accounts, accounts[picked ? 1 : 0].id);
  const enter = still ? undefined : FadeIn.duration(200);
  const leave = still ? undefined : FadeOut.duration(160);
  const scale = width / WIDTH;
  return (
    <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants"
      style={[styles.stage, { width, height: innerHeight ? innerHeight * scale : undefined }]}>
      {/* A escala não muda a medida do layout: o cartão recebe a altura medida já reduzida. */}
      <View onLayout={(e) => setInnerHeight(e.nativeEvent.layout.height)} style={[styles.surface, { width: WIDTH, transform: [{ scale }] }]}>
        <RowGroup>
          <SettingRow icon="CircleUser" label={m.mobile_create_antigravity_account()} value={antigravityAccountLabel(chosen)}
            actions={actions} onAction={noop} />
          <SettingRow icon="SquareTerminal" label={m.criar_modo_exec()} actions={[]} onAction={noop}
            value={extra ? m.criar_modo_exec_headless() : m.criar_modo_exec_tmux()} />
        </RowGroup>
        {/* A linha fica montada e dá a altura: o cartão não pula quando ela aparece. */}
        <View style={extra ? undefined : styles.hidden}>
          <Animated.View key={extra ? 'extra' : 'default'} entering={extra ? enter : undefined}><AgyExtraHint /></Animated.View>
        </View>
        {/* O menu preso à linha, como o painel que o toque abre na tela real. */}
        {open ? (
          <Animated.View entering={enter} exiting={leave} style={styles.menu}>
            <SettingsList searchable={false} onPick={noop} items={actions.map((it) => ({ id: it.id, label: it.title, hint: it.subtitle,
              selected: it.state === 'on' }))} />
          </Animated.View>
        ) : null}
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  surface: { transformOrigin: 'top left', gap: theme.base.space[2], padding: theme.base.space[3] },
  hidden: { opacity: 0 },
  menu: {
    position: 'absolute', top: theme.base.space[3] + 44, right: theme.base.space[4], width: 220, padding: theme.base.space[1],
    borderRadius: theme.base.radius.md, borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default,
    backgroundColor: theme.tokens.bg.elevated, shadowColor: '#000', shadowOpacity: 0.3, shadowRadius: 14,
    shadowOffset: { width: 0, height: 6 }, elevation: 10,
  },
}));
