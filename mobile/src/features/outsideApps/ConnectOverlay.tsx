import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, Keyboard, Linking, Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import Animated, { Easing, FadeInDown, FadeOut, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import * as Clipboard from 'expo-clipboard';
import { router } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { scheduleOnRN } from 'react-native-worklets';
import {
  answerOutsideRequest, closeOutsideWindow, connectedOf, errorClass, openOutsideWindow, outsideApp, outsideAppCopy, outsideAppLink, outsideAppName, outsidePhase, registrarDiag,
  type OutsideAppKind, type OutsideAppsView, type OutsidePhase, type OutsideRequest, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { RootLayer } from '../../ui/RootLayer';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors } from '../config/colors';
import { GhostButton, MainButton } from '../mainMachine/Buttons';
import { Fade, Glow, StepLine } from '../mainMachine/MainMachineGate';
import { OUT, STAGE_HEIGHT, useClock } from '../mainMachine/Stage';
import { AppsStage, type AppsPhase } from './AppsStage';
import { AbilityRow, AppChoice, RequestRow } from './ConnectRows';
import { ABILITIES, abilityStart, ABILITY_TRIP, connectSteps, connectedName, LINK_MS, splitCode } from './model';
import type { OutsideFailure } from './store';

const SHEET = Easing.bezierFn(0.32, 0.72, 0, 1);
const SLOW_MS = 20_000;
const MAX_WIDTH = 560;
const ROW = 62;
const ROWS = 5;

type Shown = 'need' | 'choose' | OutsidePhase;
const STAGE: Record<Shown, AppsPhase> = { need: 'choose', choose: 'choose', steps: 'steps', expired: 'steps', declined: 'steps', allow: 'allow', linking: 'linking', done: 'done' };

/** Conectar um app, em tela cheia. `first`: o app já escolhido na página. `onClose` leva o app que ficou conectado. */
export function ConnectOverlay({ server, view, failure, first, refresh, onClose }: {
  server: Server; view: OutsideAppsView; failure: OutsideFailure; first: OutsideAppKind; refresh: () => Promise<void>; onClose: (connected: string | null) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { width, height, fontScale } = useWindowDimensions();
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  const clock = useClock(!still && !away);

  const [kind, setKind] = useState<OutsideAppKind | null>(first);
  const [choosing, setChoosing] = useState(false);
  // A espera foi pedida e ainda não voltou na leitura: até lá vale a tela dos passos, e não "o tempo acabou".
  const [opening, setOpening] = useState(true);
  const [sent, setSent] = useState(false);
  const [beats, setBeats] = useState(0);
  const [deciding, setDeciding] = useState<string | null>(null);
  const [finished, setFinished] = useState<string | null>(null);
  const [settled, setSettled] = useState(false);
  const [slow, setSlow] = useState(false);
  const [error, setError] = useState('');
  const attempt = useRef(0);
  const openWindow = useRef(false);

  const entry = kind ? outsideApp(kind) : null;
  const live: OutsidePhase = finished !== null ? 'done' : opening || !kind ? 'steps' : outsidePhase(view, kind);
  const real: Shown = !view.address && live !== 'done' ? 'need' : choosing || !kind ? 'choose' : live;
  const linking = real === 'linking' || real === 'done';
  const shown: Shown = real === 'done' && !settled ? 'linking' : real;
  const found = !opening && view.window?.stage === 'found';
  const newApp = view.apps.find((app) => app.id === (finished ?? view.window?.app_id));
  // "Outro app" ganha o nome com que ele se apresenta.
  const name = !entry ? '' : entry.kind !== 'other' ? outsideAppName(entry) : newApp ? connectedName(newApp) : (live === 'allow' && view.requests[0]?.name) || outsideAppName(entry);

  // ---- Entrada e saída ----
  const lift = useSharedValue(still ? 0 : 1);
  const leaving = useRef(false);
  useEffect(() => {
    Keyboard.dismiss();
    lift.value = still ? 0 : withTiming(0, { duration: 550, easing: SHEET });
  }, [lift, still]);
  const leave = (then?: () => void) => {
    if (leaving.current) return;
    leaving.current = true;
    const finish = () => { onClose(finished); then?.(); };
    if (still) { finish(); return; }
    lift.value = withTiming(1, { duration: 450, easing: SHEET }, () => { scheduleOnRN(finish); });
  };
  const slide = useAnimatedStyle(() => ({ transform: [{ translateY: lift.value * height }] }));

  const close = useRef(() => {});
  close.current = () => {
    if (!openWindow.current) return;
    openWindow.current = false;
    closeOutsideWindow(server).catch((e: unknown) => {
      registrarDiag({ evento: 'outside_apps.close_failed', nivel: 'aviso', codigo: 'outside_apps_close_failed', classe: errorClass(e) }, server.baseUrl);
    });
  };
  // Qualquer saída, inclusive a tela de baixo sumir: ninguém entra sem esta tela à vista.
  useEffect(() => () => close.current(), []);

  // ---- Ligação ----
  const connect = async (app: OutsideAppKind) => {
    const turn = ++attempt.current;
    setKind(app); setChoosing(false); setOpening(true); setSent(false); setFinished(null); setSlow(false); setError('');
    openWindow.current = true;
    try {
      await openOutsideWindow(server, app);
      await refresh();
      if (turn === attempt.current) setOpening(false);
    } catch {
      if (turn !== attempt.current) return;
      haptic.error();
      setOpening(false); setChoosing(true); setError(m.outside_apps_action_failed());
      // O Connect pode ter desligado neste meio-tempo: a releitura troca a tela.
      refresh().catch(() => {});
    }
  };
  // Com o Connect desligado, a ligação começa quando o endereço aparecer.
  const started = useRef(false);
  useEffect(() => {
    if (!view.address || started.current) return;
    started.current = true;
    void connect(first);
  }, [view.address]);

  useEffect(() => {
    if (live !== 'done' || opening || choosing || finished !== null || !kind) return;
    openWindow.current = false;
    setFinished(view.window?.app_id ?? connectedOf(view, kind)[0]?.id ?? '');
  }, [live, opening, choosing, finished, kind, view]);

  useEffect(() => {
    if (!linking) { setSettled(false); return; }
    const timer = setTimeout(() => setSettled(true), still ? 0 : LINK_MS);
    return () => clearTimeout(timer);
  }, [linking, still]);
  useEffect(() => {
    if (real !== 'linking') { setSlow(false); return; }
    const timer = setTimeout(() => setSlow(true), SLOW_MS);
    return () => clearTimeout(timer);
  }, [real]);
  useEffect(() => { if (shown === 'allow') haptic.attention(); else if (shown === 'done') haptic.connected(); }, [shown]);

  // ---- Toques ----
  const address = view.address ?? '';
  const copy = async () => {
    if (!entry) return;
    setError('');
    try {
      if (await Clipboard.setStringAsync(outsideAppCopy(entry, address)) === false) throw new Error('clipboard_refused');
    } catch {
      haptic.error(); setError(m.outside_apps_copy_failed());
      return;
    }
    haptic.success(); setSent(true); setBeats((n) => n + 1);
  };
  const openLink = async () => {
    if (!entry) return;
    setError('');
    try { await Linking.openURL(outsideAppLink(entry, address)); } catch {
      haptic.error(); setError(m.outside_apps_action_failed());
      return;
    }
    if (entry.handoff === 'open') { setSent(true); setBeats((n) => n + 1); }
  };
  const decide = async (requests: readonly OutsideRequest[], decision: 'allow' | 'decline') => {
    if (deciding !== null || !requests.length) return;
    haptic.selection(); setError(''); setDeciding(requests[0].id);
    try {
      for (const request of requests) await answerOutsideRequest(server, request.id, decision);
      if (decision === 'allow') setBeats((n) => n + 1);
      await refresh();
    } catch {
      haptic.error(); setError(m.outside_apps_action_failed());
      refresh().catch(() => {});
    } finally { setDeciding(null); }
  };
  const pick = (app: OutsideAppKind) => { haptic.selection(); setError(''); setKind((now) => (now === app ? null : app)); };
  // Com a ligação por fazer, voltar leva à escolha do app; nas outras telas, fecha.
  const returns = shown === 'steps' || shown === 'allow' || shown === 'declined' || shown === 'expired';
  const back = () => {
    if (returns) {
      haptic.selection();
      attempt.current += 1;
      close.current();
      setOpening(false); setError(''); setChoosing(true);
    } else leave();
  };
  // ---- Textos ----
  const app = { app: name };
  const many = view.requests.length > 1;
  const code = view.requests[0]?.code ?? '';
  const [title, body] = shown === 'need' ? [m.outside_apps_need_connect_title(), m.outside_apps_need_connect_body({ machine: server.label })]
    : shown === 'choose' ? [m.outside_apps_intro_title(), m.outside_apps_intro_body()]
      : shown === 'steps' ? [m.outside_apps_steps_title(app), entry?.handoff === 'open' ? m.outside_apps_steps_body_open() : m.outside_apps_steps_body()]
        : shown === 'allow' ? [m.outside_apps_allow_title(app), many ? m.outside_apps_allow_many(app) : m.outside_apps_allow_body({ code })]
          : shown === 'linking' ? [m.outside_apps_linking_title(app), slow ? m.outside_apps_linking_slow(app) : m.outside_apps_linking_body()]
            : shown === 'done' ? [m.outside_apps_done_title(app), m.outside_apps_done_body()]
              : shown === 'declined' ? [m.outside_apps_declined_title(), m.outside_apps_declined_body()] : [m.outside_apps_expired_title(), m.outside_apps_expired_body()];
  const status = shown === 'allow' ? m.outside_apps_state_asking() : shown === 'linking' ? m.outside_apps_linking_title(app) : shown === 'done' ? m.outside_apps_connected()
    : shown === 'steps' && sent ? m.outside_apps_step_waiting(app) : m.outside_apps_state_missing();
  useEffect(() => { AccessibilityInfo.announceForAccessibility(`${title}. ${body}`); }, [title, body]);
  const problem = error || (failure ? m.outside_apps_load_failed() : '');
  useEffect(() => { if (problem) AccessibilityInfo.announceForAccessibility(problem); }, [problem]);

  // ---- Medidas: letra grande e tela baixa tiram lugar do palco, nunca do botão ----
  const column = Math.min(width, MAX_WIDTH);
  const top = Math.max(insets.top - 8, theme.base.space[3]);
  const bottom = Math.max(insets.bottom, theme.base.space[4]);
  const text = Math.max(1, fontScale);
  const room = (rows: number) => (height - top - 104 * text - 80 - 18 * text - bottom - rows * ROW * text) / STAGE_HEIGHT;
  const scale = Math.min(1, Math.max(0.5, room(ROWS)));
  const roomy = room(2) >= 0.5;
  const scroll = useRef<ScrollView>(null);
  useEffect(() => { scroll.current?.scrollTo({ y: 0, animated: false }); }, [shown]);

  const connected = useMemo(() => view.apps.map((one) => one.kind as OutsideAppKind), [view.apps]);
  const [before, after] = splitCode(code);
  const busy = deciding !== null;
  const arrived = shown === 'linking' || shown === 'done';

  const actions = shown === 'need' ? <MainButton label={m.outside_apps_need_connect_open()} look="accent" onPress={() => leave(() => router.push('/connect' as never))} />
    : shown === 'choose' ? kind ? <MainButton label={m.outside_apps_connect_app(app)} look="accent" onPress={() => { haptic.selection(); void connect(kind); }} /> : <MainButton label={m.outside_apps_pick()} look="off" />
      : shown === 'steps' && entry ? <StepActions handoff={entry.handoff} name={name} link={!!entry.link} sent={sent} opening={opening} onCopy={() => { void copy(); }} onOpen={() => { void openLink(); }} />
        : shown === 'allow' ? many ? null : <MainButton label={m.outside_apps_allow()} look={busy ? 'busy' : 'accent'} onPress={busy ? undefined : () => { void decide(view.requests, 'allow'); }} />
          : shown === 'linking' ? <MainButton label={m.outside_apps_linking_title(app)} look="busy" />
            : shown === 'done' ? <MainButton label={m.outside_apps_continue()} look="plain" onPress={() => { haptic.selection(); leave(); }} />
              : <MainButton label={m.outside_apps_retry()} look="accent" onPress={() => { haptic.selection(); if (kind) void connect(kind); }} />;
  const hint = shown === 'choose' || shown === 'steps' ? m.outside_apps_find_later() : shown === 'done' ? m.outside_apps_done_hint() : '';

  return <RootLayer onClose={back} transparent>
    <Animated.View accessibilityViewIsModal style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.bg.base }, slide]}>
      <Glow clock={clock} color={theme.tokens.accent.base} />
      <View style={[styles.column, { width: column, paddingTop: top }]}>
        <ScrollView ref={scroll} style={styles.flex} contentContainerStyle={styles.scroll} alwaysBounceVertical={false}>
          {roomy ? <View style={{ height: STAGE_HEIGHT * scale }}>
            <View style={[styles.stage, { left: (column - column / scale) / 2, transform: [{ scale }] }]}>
              <AppsStage chosen={shown === 'need' ? null : kind} name={name} status={status} connected={connected} phase={STAGE[shown]} waiting={sent} beats={beats} width={column / scale} clock={clock} />
            </View>
          </View> : <View style={styles.noStage} />}
          <View style={styles.text}>
            <Animated.View key={title} entering={still ? undefined : FadeInDown.duration(350).easing(OUT).withInitialValues({ transform: [{ translateY: 8 }] })}
              exiting={still ? undefined : FadeOut.duration(200)}>
              <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
              {shown === 'allow' && !many ? <Text style={[styles.body, { color: c.muted }]}>{before}<Text style={[styles.code, { color: c.text }]}>{code}</Text>{after}</Text>
                : <Text style={[styles.body, { color: c.muted }]}>{body}</Text>}
            </Animated.View>
          </View>
          <View style={styles.list}>
            {shown === 'choose' ? <Fade key="choose" still={still}><AppChoice kind={kind} connected={connected} onPick={pick} /></Fade>
              : shown === 'steps' && entry ? <Fade key="steps" still={still}>
                {connectSteps(entry, name, sent, found, server.label).map((step, index, all) => <StepLine key={step.id} icon={step.icon} title={step.title} text={step.text} state={step.state} index={index} last={index === all.length - 1} />)}
              </Fade>
                : shown === 'allow' && many ? <Fade key="many" still={still}>
                  {view.requests.map((request) => <RequestRow key={request.id} request={request} busy={deciding === request.id} disabled={busy} onAllow={() => { void decide([request], 'allow'); }} />)}
                </Fade>
                  : shown === 'allow' || arrived ? <Fade key="abilities" still={still}>
                    {ABILITIES.map((ability, index) => <AbilityRow key={ability.id} ability={ability} index={index} on={arrived} delay={abilityStart(index) + ABILITY_TRIP} />)}
                  </Fade> : null}
          </View>
        </ScrollView>
        <View style={[styles.foot, { paddingBottom: bottom }]}>
          {problem ? <Text accessibilityRole="alert" style={[styles.error, { color: theme.tokens.status.error }]}>{problem}</Text> : null}
          {actions ? <View style={styles.actions}>{actions}</View> : null}
          {shown === 'allow' ? <Pressable accessibilityRole="button" accessibilityState={{ disabled: busy }} disabled={busy} onPress={() => { void decide(view.requests, 'decline'); }}
            style={({ pressed }) => [styles.decline, (pressed || busy) && styles.dim]}>
            <Text style={[styles.declineText, { color: c.text }]}>{m.outside_apps_decline()}</Text>
          </Pressable> : hint ? <Text style={[styles.hint, { color: c.faint }]}>{hint}</Text> : null}
        </View>
      </View>
      <Pressable accessibilityRole="button" accessibilityLabel={returns ? m.comum_voltar() : m.sessao_fechar()} onPress={back}
        style={({ pressed }) => [styles.close, { top: Math.max(insets.top, theme.base.space[2]) }, pressed && styles.dim]}>
        <Icon name={returns ? 'ChevronLeft' : 'X'} size={22} color={c.muted} />
      </Pressable>
    </Animated.View>
  </RootLayer>;
}

function StepActions({ handoff, name, link, sent, opening, onCopy, onOpen }: {
  handoff: 'message' | 'address' | 'open'; name: string; link: boolean; sent: boolean; opening: boolean; onCopy: () => void; onOpen: () => void;
}) {
  const open = m.outside_apps_open_app({ app: name });
  const copy = handoff === 'message' ? m.outside_apps_copy_message() : m.outside_apps_copy_address();
  if (opening) return <MainButton label={handoff === 'open' ? open : copy} look="busy" />;
  if (handoff === 'open') return <MainButton label={open} look="accent" onPress={onOpen} />;
  if (!sent) return <MainButton label={copy} look="accent" onPress={onCopy} />;
  return <>
    <GhostButton label={m.outside_apps_copy_again()} onPress={onCopy} />
    {link ? <MainButton label={open} look="accent" onPress={onOpen} /> : null}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  column: { flex: 1, alignSelf: 'center' },
  stage: { position: 'absolute', top: 0, transformOrigin: 'top' },
  noStage: { height: 44 },
  text: { minHeight: 104, paddingHorizontal: theme.base.space[6] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.44, textAlign: 'center' },
  body: { marginTop: theme.base.space[2], fontSize: theme.base.text.sm, lineHeight: 21, textAlign: 'center' },
  code: { fontWeight: theme.base.weight.bold, letterSpacing: 2 },
  scroll: { flexGrow: 1, paddingBottom: theme.base.space[2] },
  list: { paddingHorizontal: theme.base.space[4] },
  foot: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  error: { marginBottom: theme.base.space[2], fontSize: theme.base.text.xs, lineHeight: 18, textAlign: 'center' },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  hint: { marginTop: theme.base.space[3], fontSize: theme.base.text.xs, textAlign: 'center' },
  decline: { minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  declineText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  close: { position: 'absolute', left: theme.base.space[2], width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  dim: { opacity: 0.5 },
}));
