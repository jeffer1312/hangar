import { useEffect, useState } from 'react';
import { ActivityIndicator, Modal, Pressable, Text, View } from 'react-native';
import Animated, {
  cancelAnimation, Easing, useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withRepeat, withSequence, withTiming,
  type EntryExitAnimationFunction,
} from 'react-native-reanimated';
import Svg, { Circle, Path } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { superficie } from '../../theme/superficie';
import { prefs } from '../../stores/prefs';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { withAlpha } from '../config/colors';
import { Notice } from '../machines/parts';
import { featuredApps, readsApp, type AssistantIntegration } from '@hangar/core';
import { AppLogo, AppRow } from './AssistantApps';
import { ASSISTANT_GLOW, AssistantMark } from './AssistantMark';
import * as m from '@hangar/core/src/paraglide/messages';

// A abertura aparece uma vez por aparelho.
const SEEN_KEY = 'assistant-intro-seen';
export const introSeen = () => prefs.getBoolean(SEEN_KEY) === true;
export const markIntroSeen = () => prefs.set(SEEN_KEY, true);

const enterFrom = (delay: number): EntryExitAnimationFunction => () => {
  'worklet';
  return {
    initialValues: { opacity: 0, transform: [{ translateY: 12 }] },
    animations: {
      opacity: withDelay(delay, withTiming(1, { duration: 450 })),
      transform: [{ translateY: withDelay(delay, withTiming(0, { duration: 450, easing: Easing.bezier(0.2, 0.8, 0.2, 1) })) }],
    },
  };
};

/**
 * Abertura do Assistente em quatro telas, por cima do app: o que ele faz, de onde lê, como aprovar e o
 * pronto. A segunda mostra os apps com o estado real (`apps` nulo: ainda sem o estado); conectar fecha a
 * abertura e leva às integrações. A terceira liga o Assistente (`onTurnOn`) quando ele ainda está desligado.
 */
export function AssistantIntro({ enabled, apps, onTurnOn, onConnect, onClose }: {
  enabled: boolean; apps: AssistantIntegration[] | null; onTurnOn: () => Promise<void>; onConnect: () => void;
  onClose: (turnedOn: boolean) => void;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [step, setStep] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [turnedOn, setTurnedOn] = useState(false);
  const close = () => { markIntroSeen(); onClose(turnedOn); };
  const connect = () => { close(); onConnect(); };
  const next = async () => {
    if (step < 2) { haptic.selection(); setStep(step + 1); return; }
    if (step === 3) { close(); return; }
    if (enabled) { setStep(3); return; }
    setBusy(true); setError('');
    try { await onTurnOn(); haptic.success(); setTurnedOn(true); setStep(3); }
    catch (e) { haptic.error(); setError(e instanceof Error && e.message ? e.message : m.assistant_error_generic()); }
    finally { setBusy(false); }
  };
  const label = step < 2 ? m.assistant_intro_next() : step === 2 ? m.assistant_turn_on() : m.assistant_intro_open();
  const [title, body] = [
    [m.assistant_intro_1_title(), m.assistant_intro_1_body()],
    [m.assistant_intro_2_title(), m.assistant_intro_2_body()],
    [m.assistant_intro_3_title(), m.assistant_intro_3_body()],
    [m.assistant_intro_4_title(), m.assistant_intro_4_body()],
  ][step];
  return (
    <Modal visible transparent animationType={reduced ? 'none' : 'fade'} statusBarTranslucent onRequestClose={close}>
      <View style={[styles.backdrop, { backgroundColor: withAlpha(theme.tokens.bg.base, 0.94) }]}>
        <View style={styles.panel}>
          {step < 3 ? <View style={styles.progress} accessible accessibilityLabel={m.assistant_intro_step({ n: step + 1, total: 3 })}>
            {[0, 1, 2].map((k) => <View key={k} style={[styles.bar, k === step ? styles.barOn : { backgroundColor: theme.tokens.border.default }]} />)}
          </View> : null}
          {/* A chave remonta a tela: cada passo começa as próprias animações do zero. */}
          <View key={step} style={styles.step}>
            {step === 3 ? <DoneArt still={reduced} /> : null}
            <Text style={styles.title} accessibilityRole="header">{title}</Text>
            <Text style={styles.body}>{body}</Text>
            {step === 0 ? <RadarArt still={reduced} /> : step === 1 ? <OrbitArt still={reduced} apps={apps} onConnect={connect} /> : step === 2 ? <CardArt still={reduced} /> : null}
          </View>
          {error ? <Notice text={error} error /> : null}
          <Pressable onPress={() => void next()} disabled={busy} accessibilityRole="button" accessibilityState={{ busy, disabled: busy }}
            style={({ pressed }) => [styles.button, { backgroundColor: theme.tokens.text.primary, opacity: pressed || busy ? 0.8 : 1 }]}>
            {busy ? <ActivityIndicator color={theme.tokens.bg.base} /> : <Text style={[styles.buttonText, { color: theme.tokens.bg.base }]}>{label}</Text>}
          </Pressable>
        </View>
      </View>
    </Modal>
  );
}

function RadarArt({ still }: { still: boolean }) {
  const { theme } = useUnistyles();
  const items: [IconName, string][] = [['Clock', m.assistant_intro_1_a()], ['MessageSquare', m.assistant_intro_1_b()], ['Mail', m.assistant_intro_1_c()]];
  return <>
    <View style={styles.art}>
      {still ? null : <><Ping delay={0} /><Ping delay={1200} /></>}
      <AssistantMark size={72} color={theme.tokens.text.primary} running />
    </View>
    <View style={styles.list}>
      {items.map(([icon, text], k) => <Animated.View key={text} entering={still ? undefined : enterFrom(200 + k * 400)} style={styles.chip}>
        <Icon name={icon} size={14} color={theme.tokens.text.secondary} />
        <Text style={styles.chipText} numberOfLines={2}>{text}</Text>
        <Icon name="Check" size={14} color={theme.tokens.status.success} />
      </Animated.View>)}
    </View>
  </>;
}

function Ping({ delay }: { delay: number }) {
  const t = useSharedValue(0);
  useEffect(() => {
    t.value = withDelay(delay, withRepeat(withTiming(1, { duration: 2400, easing: Easing.out(Easing.quad) }), -1, false));
    return () => cancelAnimation(t);
  }, [delay, t]);
  const style = useAnimatedStyle(() => ({ opacity: 0.9 * (1 - t.value), transform: [{ scale: 0.6 + t.value }] }));
  return <Animated.View style={[styles.ping, style]} />;
}

const ORBIT = 168;
const LOGO = 40;
function OrbitArt({ still, apps, onConnect }: { still: boolean; apps: AssistantIntegration[] | null; onConnect: () => void }) {
  const { theme } = useUnistyles();
  const turn = useSharedValue(0);
  useEffect(() => {
    if (still) return;
    turn.value = withRepeat(withTiming(360, { duration: 9000, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(turn);
  }, [still, turn]);
  const orbit = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  const upright = useAnimatedStyle(() => ({ transform: [{ rotate: `${-turn.value}deg` }] }));
  const r = (ORBIT - LOGO) / 2;
  const at = (deg: number) => ({ left: r + r * Math.cos((deg * Math.PI) / 180), top: r + r * Math.sin((deg * Math.PI) / 180) });
  const logos = [['slack', -90], ['gmail', 150], ['googlecalendar', 30]] as const;
  // Só os apps de destaque nas linhas; a leitura conta todos, inclusive o personalizado sem logo, que fica fora delas.
  const featured = apps ? featuredApps(apps) : null;
  const reading = apps?.some(readsApp) ?? false;
  return <>
    <View style={styles.art}>
      <Animated.View style={[{ position: 'absolute', width: ORBIT, height: ORBIT }, orbit]}>
        {logos.map(([logo, deg]) => <Animated.View key={logo} style={[{ position: 'absolute', ...at(deg) }, upright]}><AppLogo logo={logo} size={LOGO} /></Animated.View>)}
      </Animated.View>
      <AssistantMark size={56} color={theme.tokens.text.primary} running />
    </View>
    <View style={styles.apps}>
      {featured === null ? <View style={styles.stepRow}>
        <ActivityIndicator size="small" color={ASSISTANT_GLOW} style={styles.spinner} />
        <Text style={styles.stepText}>{m.assistant_intro_2_loading()}</Text>
      </View>
      : featured.map((app, k) => <Animated.View key={app.id} entering={still ? undefined : enterFrom(200 + k * 150)}>
        <AppRow app={app} onConnect={onConnect} tick />
      </Animated.View>)}
      {featured !== null && !reading ? <Text style={styles.hint}>{m.assistant_intro_2_none()}</Text> : null}
    </View>
  </>;
}

function CardArt({ still }: { still: boolean }) {
  const { theme } = useUnistyles();
  const press = useSharedValue(1);
  useEffect(() => {
    if (still) return;
    press.value = withRepeat(withSequence(withDelay(1600, withTiming(0.94, { duration: 180 })), withTiming(1, { duration: 220 }), withTiming(1, { duration: 600 })), -1, false);
    return () => cancelAnimation(press);
  }, [still, press]);
  const pressed = useAnimatedStyle(() => ({ transform: [{ scale: press.value }] }));
  return <View style={styles.art}>
    <Animated.View entering={still ? undefined : enterFrom(0)} style={[styles.demoCard, { borderColor: theme.tokens.border.subtle }]}>
      <Text style={styles.demoTag}>{m.assistant_task_tag()}</Text>
      <Text style={styles.demoTitle}>{m.assistant_intro_3_card_title()}</Text>
      <Text style={styles.demoBody}>{m.assistant_intro_3_card_body()}</Text>
      <View style={styles.demoActions}>
        <View style={[styles.demoButton, { borderColor: theme.tokens.border.default }]}><Text style={styles.demoButtonText}>{m.assistant_hide()}</Text></View>
        <Animated.View style={[styles.demoButton, { backgroundColor: theme.tokens.text.primary, borderColor: theme.tokens.text.primary }, pressed]}>
          <Text style={[styles.demoButtonText, { color: theme.tokens.bg.base }]}>{m.assistant_start()}</Text>
        </Animated.View>
      </View>
    </Animated.View>
  </View>;
}

const AnimatedCircle = Animated.createAnimatedComponent(Circle);
const AnimatedPath = Animated.createAnimatedComponent(Path);
function DoneArt({ still }: { still: boolean }) {
  const ring = useSharedValue(still ? 0 : 160);
  const tick = useSharedValue(still ? 0 : 40);
  const pop = useSharedValue(still ? 1 : 0.4);
  useEffect(() => {
    if (still) return;
    ring.value = withTiming(0, { duration: 700 });
    tick.value = withDelay(600, withTiming(0, { duration: 450 }));
    pop.value = withTiming(1, { duration: 500, easing: Easing.bezier(0.2, 1.6, 0.4, 1) });
  }, [still, ring, tick, pop]);
  const ringProps = useAnimatedProps(() => ({ strokeDashoffset: ring.value }));
  const tickProps = useAnimatedProps(() => ({ strokeDashoffset: tick.value }));
  const popStyle = useAnimatedStyle(() => ({ transform: [{ scale: pop.value }] }));
  return <Animated.View style={[styles.doneArt, popStyle]} accessible={false} importantForAccessibility="no-hide-descendants">
    <Svg width={96} height={96} viewBox="0 0 60 60">
      <AnimatedCircle cx={30} cy={30} r={25} stroke={ASSISTANT_GLOW} strokeWidth={3} fill={withAlpha(ASSISTANT_GLOW, 0.12)} strokeDasharray="160" animatedProps={ringProps} />
      <AnimatedPath d="M19 31l7 7 15-16" stroke="#ffffff" strokeWidth={4} fill="none" strokeLinecap="round" strokeLinejoin="round" strokeDasharray="40" animatedProps={tickProps} />
    </Svg>
  </Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  backdrop: { flex: 1, alignItems: 'center', justifyContent: 'center', padding: theme.base.space[6] },
  panel: { width: '100%', maxWidth: 420, alignItems: 'center', gap: theme.base.space[4] },
  progress: { flexDirection: 'row', gap: theme.base.space[1.5] },
  bar: { width: 18, height: 4, borderRadius: theme.base.radius.full },
  barOn: { width: 30, backgroundColor: ASSISTANT_GLOW },
  step: { alignSelf: 'stretch', alignItems: 'center', gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary, textAlign: 'center' },
  body: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center', maxWidth: 340 },
  art: { height: 190, alignSelf: 'stretch', alignItems: 'center', justifyContent: 'center' },
  ping: { position: 'absolute', width: 120, height: 120, borderRadius: theme.base.radius.full, borderWidth: 1, borderColor: withAlpha(ASSISTANT_GLOW, 0.5) },
  list: { alignItems: 'center', gap: theme.base.space[2] },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.full, borderWidth: 1,
    borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme), paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  chipText: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary, flexShrink: 1 },
  apps: { alignSelf: 'stretch', gap: theme.base.space[1] },
  stepRow: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2] },
  spinner: { width: 14, height: 14 },
  stepText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  hint: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary, textAlign: 'center', marginTop: theme.base.space[1] },
  demoCard: { width: '90%', maxWidth: 300, borderWidth: 1, borderRadius: theme.base.radius.lg, padding: theme.base.space[3], gap: theme.base.space[1],
    backgroundColor: superficie(theme) },
  demoTag: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  demoTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  demoBody: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  demoActions: { flexDirection: 'row', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  demoButton: { flex: 1, alignItems: 'center', borderWidth: 1, borderRadius: theme.base.radius.sm, paddingVertical: theme.base.space[1.5] },
  demoButtonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  doneArt: { alignItems: 'center', justifyContent: 'center', height: 120 },
  button: { alignSelf: 'stretch', minHeight: 48, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[6] },
  buttonText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
}));
