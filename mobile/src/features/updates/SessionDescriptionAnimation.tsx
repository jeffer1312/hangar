import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, FadeInDown, FadeOut, useAnimatedStyle, useReducedMotion, withSequence, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { SessionAvatar } from '../sessions/SessionAvatar';
import { SessionDescriptionLine } from '../../chat/ChatHeader';
import { MultilineInput } from '../../ui/MultilineInput';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `descricao-da-sessao`: sem descrição o cabeçalho não tem a linha, então o caminho é o ⋯; a folha abre
// com o campo vazio, a frase se digita letra a letra, o Confirmar fecha a folha e a linha aparece sob o nome.
const CYCLE = 6.5;
const PRESS = 0.6;
const OPEN = 1;
const TYPE_START = 1.5;
const TYPE_GAP = 0.05;
const CONFIRM = 3.9;
const SAVED = 4.3;
// Movimento reduzido: a descrição já salva sob o nome, que é o que a novidade promete.
const STILL = 5;
// Nome da sessão é dado, não texto de interface.
const NAME = 'ABC-123';

const avatar = { provider: 'claude', engine: null, limited: false, status_line: null, context: null, state: 'idle' } as const;

/** Folha aberta, letras digitadas e toques no instante `t` do roteiro. */
export function frameAt(t: number, text: string) {
  const letters = Array.from(text);
  const typed = letters.filter((_, i) => t >= TYPE_START + i * TYPE_GAP).length;
  return {
    more: t >= PRESS && t < SAVED, sheet: t >= OPEN && t < SAVED, value: letters.slice(0, typed).join(''),
    confirm: t >= CONFIRM && t < SAVED, saved: t >= SAVED,
  };
}

export function SessionDescriptionAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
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
  const demo = m.news_session_description_demo();
  const steps = useMemo(() => [
    PRESS, OPEN, ...Array.from(demo).map((_, i) => TYPE_START + i * TYPE_GAP), CONFIRM, SAVED,
  ], [demo]);
  const t = useScriptStep(steps, CYCLE, STILL, still);
  const frame = frameAt(t, demo);
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(200);
  const changed = frame.value.length > 0;
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    <View style={styles.bar}>
      <SessionAvatar session={avatar} size={30} />
      <Text style={[styles.name, { color: theme.tokens.text.primary }]} numberOfLines={1}>{NAME}</Text>
      <Press on={frame.more} still={still}>
        <View style={[styles.more, frame.more && styles.pressed]}>
          <Icon name="Ellipsis" size={18} color={theme.tokens.text.secondary} />
        </View>
      </Press>
    </View>
    {/* Altura da linha reservada: o cabeçalho não pula quando a descrição entra. */}
    <View style={styles.descriptionRow}>
      {frame.saved ? <Animated.View entering={enter}>
        <SessionDescriptionLine text={demo} />
      </Animated.View> : null}
    </View>
    {/* Altura reservada para a folha: o cartão não muda de tamanho entre os passos. */}
    <View style={styles.sheetArea}>
      {frame.sheet ? <Animated.View entering={still ? undefined : FadeInDown.duration(260)} exiting={exit}
                                    style={[styles.sheet, { backgroundColor: superficie(theme, 0.9), borderColor: theme.tokens.border.subtle }]}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{m.session_description_aria()}</Text>
        <View style={[styles.field, { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}>
          <MultilineInput multiline={false} value={frame.value} editable={false} placeholder={m.session_description_add()} />
        </View>
        <View style={styles.buttons}>
          <View style={styles.button}><Text style={{ color: theme.tokens.text.secondary }}>{m.comum_cancelar()}</Text></View>
          <Press on={frame.confirm} still={still}>
            <View style={[styles.button, frame.confirm && styles.pressed]}>
              <Text style={{ color: changed ? theme.tokens.accent.base : theme.tokens.text.muted, fontWeight: theme.base.weight.semibold }}>
                {m.comum_confirmar()}
              </Text>
            </View>
          </Press>
        </View>
      </Animated.View> : null}
    </View>
  </View>;
}

/** O toque: a peça afunda e volta, na thread de UI. */
function Press({ on, still, children }: { on: boolean; still: boolean; children: React.ReactNode }) {
  const style = useAnimatedStyle(() => ({
    transform: [{ scale: !still && on ? withSequence(withTiming(0.94, { duration: 90 }), withTiming(1, { duration: 160 })) : 1 }],
  }), [on, still]);
  return <Animated.View style={style}>{children}</Animated.View>;
}

const styles = StyleSheet.create(theme => ({
  stage: {
    paddingTop: theme.base.space[1], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  // Medidas do cabeçalho da conversa (ChatHeader): título com avatar e o ⋯ à direita.
  bar: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 48, paddingLeft: theme.base.space[3], paddingRight: theme.base.space[1] },
  name: { flex: 1, minWidth: 0, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  more: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.md },
  pressed: { backgroundColor: theme.tokens.bg.hover },
  // Na coluna do nome: recuo + avatar + vão.
  descriptionRow: {
    minHeight: 24 + theme.base.space[1], justifyContent: 'center',
    paddingLeft: theme.base.space[3] + 30 + theme.base.space[2], paddingRight: theme.base.space[2], paddingBottom: theme.base.space[1],
    borderBottomWidth: 1, borderBottomColor: theme.tokens.border.subtle,
  },
  sheetArea: { minHeight: 168, justifyContent: 'flex-end', padding: theme.base.space[2] },
  // Mesmo miolo da folha de editar a descrição (DescriptionSheet).
  sheet: { padding: theme.base.space[3], gap: theme.base.space[3], borderRadius: theme.base.radius.lg, borderCurve: 'continuous', borderWidth: 1 },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  field: { borderRadius: theme.base.radius.md, borderWidth: 1 },
  buttons: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2] },
  button: { minHeight: 44, paddingHorizontal: theme.base.space[3], justifyContent: 'center', borderRadius: theme.base.radius.md },
}));
