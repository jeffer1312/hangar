import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, AppState, Text, View, useWindowDimensions } from 'react-native';
import { useIsFocused } from 'expo-router/react-navigation';
import Animated, { FadeIn, FadeOut, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  fmtBytes, machineMoveCandidate, machineMoveConversationText, readMachineMovePreview, serverColor, type AggSession, type MachineMovePhase,
} from '@hangar/core';
import { SessionRow } from '../sessions/SessionRow';
import { SessionSectionCard } from '../sessions/SessionSection';
import { superficie } from '../../theme/superficie';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useScriptStep } from './scriptStep';
import * as m from '@hangar/core/src/paraglide/messages';

// Roteiro do `continuar-em-outra-maquina`: a folha confere as máquinas, a escolhida mostra o que vai junto e o que some,
// "Continuar lá" é apertado e a linha da sessão passa pelas fases da ida até dizer que continua na outra máquina.
// A folha repete o miolo do MachineMoveSheet com os mesmos textos: a real pede a prévia à máquina da sessão.
const CYCLE = 8.5;
const READY = 1;
const PRESS = 3.4;
const WAITING = 4;
const SENDING = 4.8;
const OPENING = 5.6;
const DONE = 6.4;
const STEPS = [READY, PRESS, WAITING, SENDING, OPENING, DONE];
// Movimento reduzido: a folha com a prévia, que diz o que vai junto e o que some.
const STILL = 2;
// Nome de branch e de arquivo são dados, não texto de interface.
const BRANCH = 'fix/login';
const DELETED = ['.env', 'dados-locais.sqlite'];

const noop = () => {};

/** Folha, prévia, botão apertado e fase da linha no instante `t` do roteiro. */
export function frameAt(t: number): { sheet: boolean; ready: boolean; pressing: boolean; phase: MachineMovePhase | null } {
  const phase: MachineMovePhase | null = t >= DONE ? 'complete' : t >= OPENING ? 'opening' : t >= SENDING ? 'sent' : t >= WAITING ? 'waiting_idle' : null;
  return { sheet: t < WAITING, ready: t >= READY, pressing: t >= PRESS && t < WAITING, phase };
}

const sample = readMachineMovePreview({
  ok: true, branch: BRANCH, local_commits: 3, changed: 5, staged: 2, untracked: 2, bytes: 1_887_437, conversation: { mode: 'native' },
  clone: false, ignored_deleted: DELETED,
}, 'news');

export function MachineMoveAnimation({ width }: { width: number }) {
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
  const f = frameAt(useScriptStep(STEPS, CYCLE, STILL, still));
  const there = m.news_rows_sample_machine();
  const machines = [
    { id: 'news-notebook', label: there, c: f.ready ? { state: 'ready' as const, preview: sample } : { state: 'loading' as const }, open: 3 },
    { id: 'news-vps', label: m.news_tags_sample_machine(), c: f.ready ? { state: 'ready' as const, preview: { ...sample, clone: true } } : { state: 'loading' as const }, open: 1 },
    { id: 'news-offline', label: m.news_connect_sample_machine(), c: { state: 'offline' as const }, open: 0 },
  ];
  // A máquina de destino é o id que ela informa; sem servidor com esse id no app, a linha mostra o próprio id.
  const row = useMemo((): AggSession => ({
    serverId: 'news', serverLabel: '', serverColor: '', provider: 'claude', tracked: true, name: m.news_rename_sample_name(), branch: BRANCH,
    state: f.phase === 'complete' ? 'idle' : 'working', last_activity: Date.now() / 1000 - 30,
    handoff: f.phase ? { state: f.phase === 'waiting_idle' ? 'waiting' : 'running', provider: 'claude', account: '', machine: there, move_phase: f.phase } : null,
  }), [f.phase, there]);
  const enter = still ? undefined : FadeIn.duration(220);
  const exit = still ? undefined : FadeOut.duration(180);
  const line = (label: string, value: string) => <View key={label} style={styles.line}>
    <Text style={styles.lineLabel}>{label}</Text>
    <Text style={styles.lineValue} numberOfLines={1}>{value}</Text>
  </View>;
  return <View ref={stage} style={[styles.stage, { width }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {f.sheet ? <Animated.View entering={enter} exiting={exit} style={styles.sheet}>
      <Text style={styles.section}>{m.machine_move_machines()}</Text>
      {machines.map((mc, i) => {
        const status = machineMoveCandidate(mc.c, mc.open);
        const on = f.ready && i === 0;
        return <View key={mc.id} style={[styles.card, on && { borderColor: theme.tokens.accent.base }, !status.selectable && styles.off]}>
          <View style={[styles.radio, on && { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.base }]} />
          <View style={styles.cardText}>
            <View style={styles.nameRow}>
              <View style={[styles.dot, { backgroundColor: mc.c.state === 'offline' ? theme.tokens.text.muted : serverColor(mc.id) }]} />
              <Text style={styles.name} numberOfLines={1}>{mc.label}</Text>
            </View>
            <Text style={styles.status} numberOfLines={1}>{status.text}</Text>
          </View>
          {mc.c.state === 'loading' ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
        </View>;
      })}
      {/* Altura da prévia reservada: o cartão não pula quando ela chega. */}
      <View style={styles.preview}>
        {f.ready ? <Animated.View entering={enter}>
          <Text style={[styles.section, styles.sectionGap]}>{m.machine_move_goes()}</Text>
          {line(m.machine_move_commits(), String(sample.local_commits))}
          {line(m.machine_move_changed(), `${sample.changed + sample.untracked} · ${fmtBytes(sample.bytes)}`)}
          {line(m.machine_move_conversation(), machineMoveConversationText(sample.conversation) ?? '')}
          <Text style={styles.danger}>{m.machine_move_deleted({ files: sample.ignored_deleted.join(', ') })}</Text>
        </Animated.View> : null}
      </View>
      <View style={[styles.primary, !f.ready && styles.off]}>
        {f.pressing ? <ActivityIndicator color={theme.tokens.bg.base} /> : <Text style={styles.primaryText}>{m.machine_move_go()}</Text>}
      </View>
    </Animated.View> : <Animated.View entering={enter} style={styles.list}>
      {/* Parado, o avatar da linha que trabalha também para. */}
      <WorkingMarkPaused.Provider value={still}>
        <SessionSectionCard index={0} total={1}>
          <SessionRow session={row} compact mostrarServidor={false} onPress={noop} />
        </SessionSectionCard>
      </WorkingMarkPaused.Provider>
    </Animated.View>}
  </View>;
}

const styles = StyleSheet.create(theme => ({
  // Altura reservada para o quadro mais alto (a folha com a prévia): o cartão não pula entre os passos.
  stage: {
    minHeight: 388, padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  sheet: { gap: theme.base.space[2] },
  list: { flex: 1, justifyContent: 'center', paddingTop: theme.base.space[6] },
  // Mesmas medidas do MachineMoveSheet.
  section: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  sectionGap: { marginBottom: theme.base.space[1] },
  card: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[2],
    borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.lg,
  },
  radio: { width: 18, height: 18, borderRadius: theme.base.radius.full, borderWidth: 2, borderColor: theme.tokens.text.muted },
  cardText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  nameRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  dot: { width: 10, height: 10, borderRadius: theme.base.radius.full },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  status: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  off: { opacity: 0.45 },
  preview: { minHeight: 140 },
  line: {
    flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[3], paddingVertical: theme.base.space[1],
    borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: theme.tokens.border.default,
  },
  lineLabel: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  lineValue: { flexShrink: 1, textAlign: 'right', fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
  danger: { fontSize: theme.base.text.xs, color: theme.tokens.status.error, marginTop: theme.base.space[1] },
  primary: { minHeight: 44, borderRadius: theme.base.radius.lg, alignItems: 'center', justifyContent: 'center', backgroundColor: theme.tokens.text.primary },
  primaryText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.bg.base },
}));
