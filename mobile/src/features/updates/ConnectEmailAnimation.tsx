import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router';
import Animated, { useAnimatedStyle, useReducedMotion, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { InfoNotice } from '../config/InfoNotice';
import { Pill } from '../config/PageHeader';
import { useSettingsColors } from '../config/colors';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { Field, Notice } from '../machines/parts';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `email-do-connect`: o aviso de conta sem e-mail, o Cadastrar e-mail, o e-mail e a senha, o código de 6
// dígitos e o e-mail confirmado na conta. Mesmo roteiro da animação do desktop.
const CYCLE = 6.5;
const OPEN = 1.2;
const TYPE_START = 1.4;
const TYPE_GAP = 0.06;
const PASSWORD = 2.4;
const SEND = 2.7;
const CODE = 3.1;
const DIGIT_START = 3.3;
const DIGIT_GAP = 0.1;
const CONFIRM = 4.1;
const DONE = 4.5;
// Movimento reduzido: o e-mail já confirmado, que é o que a novidade promete.
const STILL = 5.5;
const FADE = { duration: 220 };
const SAMPLE_CODE = '482913';
const SAMPLE_PASSWORD = '12345678';
const noop = () => {};

type Phase = 'banner' | 'form' | 'code' | 'done';

/** Etapa, letras do e-mail, senha, dígitos do código e espera da resposta no instante `t` do roteiro. */
export function frameAt(t: number, address: string) {
  const letters = Array.from(address);
  const typed = letters.filter((_, i) => t >= TYPE_START + i * TYPE_GAP).length;
  const digits = Array.from(SAMPLE_CODE).filter((_, i) => t >= DIGIT_START + i * DIGIT_GAP).length;
  const phase: Phase = t >= DONE ? 'done' : t >= CODE ? 'code' : t >= OPEN ? 'form' : 'banner';
  return {
    phase, email: letters.slice(0, typed).join(''), password: t >= PASSWORD, code: SAMPLE_CODE.slice(0, digits),
    busy: (t >= SEND && t < CODE) || (t >= CONFIRM && t < DONE),
  };
}

export function ConnectEmailAnimation({ width }: { width: number }) {
  const paused = useContext(WorkingMarkPaused);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const stage = useRef<View>(null);
  const window = useWindowDimensions();
  const c = useSettingsColors();
  const [inView, setInView] = useState(false);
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
  const address = m.news_email_sample_address();
  const steps = useMemo(() => [
    OPEN, ...Array.from(address).map((_, i) => TYPE_START + i * TYPE_GAP), PASSWORD, SEND, CODE,
    ...Array.from(SAMPLE_CODE).map((_, i) => DIGIT_START + i * DIGIT_GAP), CONFIRM, DONE,
  ], [address]);
  const t = useScriptStep(steps, CYCLE, STILL, still);
  const frame = frameAt(t, address);
  const account = m.news_login_sample_user();
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {/* A etapa do código, a mais alta, fica no layout mesmo invisível: a altura não muda de um quadro para outro. */}
    <Layer shown={frame.phase === 'code'} still={still} inFlow>
      <Text style={[styles.title, { color: c.text }]}>{m.connect_email_code_title()}</Text>
      <MachineHelp>{m.connect_email_code_hint({ email: address })}</MachineHelp>
      <MachineGroup>
        <MachineField label={m.connect_email_code()} value={frame.code} editable={false} stacked />
      </MachineGroup>
      <Press on={frame.phase === 'code' && frame.busy} still={still}>
        <MachineGroup>
          <MachineRow title={frame.busy ? m.mobile_machines_busy() : m.comum_confirmar()} action disabled={frame.code.length < SAMPLE_CODE.length} onPress={noop} />
          <MachineRow title={m.connect_email_resend()} onPress={noop} />
        </MachineGroup>
      </Press>
    </Layer>
    <Layer shown={frame.phase === 'banner'} still={still}>
      <InfoNotice text={m.connect_email_banner()} />
      <MachineGroup>
        <MachineRow title={m.connect_email_add()} action onPress={noop} />
        <MachineRow title={m.connect_email_later()} onPress={noop} />
      </MachineGroup>
    </Layer>
    <Layer shown={frame.phase === 'form'} still={still}>
      <Field label={m.connect_email()} value={frame.email} editable={false} />
      <Field label={m.connect_email_current_password()} value={frame.password ? SAMPLE_PASSWORD : ''} secureTextEntry editable={false} />
      <Press on={frame.phase === 'form' && frame.busy} still={still}>
        <View style={styles.actions}>
          <Pill label={frame.busy ? m.mobile_machines_busy() : m.connect_email_add()} disabled={!frame.password} onPress={noop} />
        </View>
      </Press>
    </Layer>
    <Layer shown={frame.phase === 'done'} still={still}>
      <MachineGroup>
        <MachineRow title={m.connect_account()} value={account} />
        <MachineRow title={m.connect_email()} value={address} />
        <MachineRow title={m.connect_email_change()} onPress={noop} />
      </MachineGroup>
      <Notice text={m.connect_email_confirmed()} />
    </Layer>
  </View>;
}

/** Uma etapa do roteiro: entra e sai esmaecendo, na thread de UI. */
function Layer({ shown, still, inFlow = false, children }: { shown: boolean; still: boolean; inFlow?: boolean; children: ReactNode }) {
  const style = useAnimatedStyle(() => ({ opacity: still ? (shown ? 1 : 0) : withTiming(shown ? 1 : 0, FADE) }), [shown, still]);
  return <Animated.View style={[inFlow ? styles.layer : styles.over, style]}>{children}</Animated.View>;
}

/** O toque: o botão afunda e volta quando a espera começa. */
function Press({ on, still, children }: { on: boolean; still: boolean; children: ReactNode }) {
  const style = useAnimatedStyle(() => ({
    transform: [{ scale: !still && on ? withSequence(withTiming(0.96, { duration: 90 }), withTiming(1, { duration: 160 })) : 1 }],
  }), [on, still]);
  return <Animated.View style={style}>{children}</Animated.View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    padding: theme.base.space[4], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  layer: { gap: theme.base.space[3] },
  over: { position: 'absolute', left: theme.base.space[4], right: theme.base.space[4], top: theme.base.space[4], gap: theme.base.space[3] },
  title: { ...theme.type.heading },
  actions: { flexDirection: 'row', justifyContent: 'flex-end' },
}));
