import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Switch, Text, View, useWindowDimensions, type LayoutChangeEvent } from 'react-native';
import Animated, { FadeInDown, useAnimatedStyle, useReducedMotion } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { useIsFocused } from 'expo-router';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/react/shallow';
import {
  MACHINE_MOVE_WAITING, fmtBytes, getMachineMovePreview, machineIdOf, machineLabel, machineMoveCandidate, machineMoveChips, machineMoveCompanions, machineMoveErrorText,
  machineMoveExcess, machineMoveFolderStays, machineMoveGitText, machineMoveHeadline, machineMoveLeftText, machineMoveLighter, machineMoveLoad, machineMoveLost, machineMoveOverRoom,
  machineMoveRefused, machineMoveStartsPicked, machineMoveStep, machineMoveUsable, machineMoveWarnings, machineMoveWeight, machineMoveWeightText, startMachineMove,
  type AggSession, type MachineMoveCandidateState, type MachineMoveChip, type MachineMovePreview, type MachineMoveRider, type MachineMoveStep,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { listedRows } from '../bench/listedSessions';
import { useSettingsColors, withAlpha } from '../config/colors';
import { OUT, Reveal, useAccentRamp, useClock, useTo, type Point } from '../mainMachine/Stage';
import { MACHINE_ICON_NAME } from '../tags/tagVisuals';
import { moveMachines } from './machines';
import { CARD_ORB_Y, FileChip, Heading, RiderCard, StepRow, WeightBar } from './MovePieces';
import { MOVE_STAGE_HEIGHT, MoveStage, type MoveFlight, type MoveOrb, type MovePlace } from './MoveStage';

type Candidate = MachineMoveCandidateState & { id?: string };
/** Uma sessão da folha; `slot` é o lugar dela no palco, a primeira é a que abriu a folha. */
interface Member { name: string; provider: string; slot: number; working: boolean }
/** A ida pedida: quem foi, para onde, e o id da mudança de cada uma. */
interface Run { serverId: string; machine: string; members: Member[]; ids: Record<string, string>; files: number }

const ROUTE_TEXT = { lan: m.machine_move_route_lan, saved: m.machine_move_route_saved, ssh: m.machine_move_route_ssh, connect: m.machine_move_route_connect };
/** Etiquetas à vista antes do "mais N". */
const CHIPS = 8;
const PAD = 16;
const GAP = 8;
const NONE: AggSession[] = [];
const keyOf = (serverId: string, name: string) => `${serverId}\n${name}`;

/** A folha "Continuar em outra máquina": as máquinas, quem vai, o que vai fora do git e, depois do pedido, a ida de cada sessão. */
export function MachineMoveSheet({ serverId, name, onDone, onOpen, onGoing }: {
  serverId: string; name: string; onDone: () => void; onOpen: (serverId: string, name: string) => void; onGoing?: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  const window = useWindowDimensions();
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  const live = useIsFocused() && !away;
  const all = useServers((s) => s.servers);
  const here = all.find((s) => s.id === serverId) ?? null;
  const targets = useMemo(() => moveMachines(all).filter((s) => s.id !== serverId), [all, serverId]);
  const tags = useSessions(useShallow((s) => targets.map((t) => s.tags?.[t.id] ?? null)));
  const hereTag = useSessions((s) => s.tags?.[serverId] ?? null);
  const offline = useSessions(useShallow((s) => targets.map((t) => s.byServer.find((b) => b.server.id === t.id)?.error === 'offline')));
  const open = useSessions(useShallow((s) => targets.map((t) => listedRows(s.byServer.find((b) => b.server.id === t.id)?.sessions)?.length ?? 0)));
  const hereRows = useSessions((s) => s.byServer.find((b) => b.server.id === serverId)?.sessions) ?? NONE;
  const sessionGone = useSessions((s) => !!s.byServer.find((b) => b.server.id === serverId)?.loaded && !s.rows.some((r) => r.serverId === serverId && r.name === name));
  const [candidates, setCandidates] = useState<Record<string, Candidate>>({});
  const [oldHere, setOldHere] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const [joined, setJoined] = useState<Record<string, boolean>>({});
  const [marks, setMarks] = useState<Record<string, boolean>>({});
  const [more, setMore] = useState(false);
  const [sending, setSending] = useState(false);
  const [sendError, setSendError] = useState('');
  const [retry, setRetry] = useState(0);
  const [run, setRun] = useState<Run | null>(null);
  const [steps, setSteps] = useState<Record<string, MachineMoveStep>>({});
  const [flight, setFlight] = useState<MoveFlight | null>(null);
  const [width, setWidth] = useState(window.width);
  const [footHeight, setFootHeight] = useState(170 + insets.bottom);
  const clock = useClock(!still && live);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const asked = useRef(new Set<string>());

  const targetKey = targets.map((t) => t.id).join('|');
  const offlineKey = offline.join('|');
  useEffect(() => {
    if (!here) return;
    let active = true;
    setOldHere(false);
    asked.current.clear();
    const set = (id: string, value: Candidate) => { if (active) setCandidates((prev) => ({ ...prev, [keyOf(id, name)]: value })); };
    targets.forEach((t, i) => {
      if (offline[i]) return;
      set(t.id, { state: 'loading' });
      void (async () => {
        const id = await machineIdOf(t);
        if (!id) { set(t.id, { state: 'offline' }); return; }
        try {
          set(t.id, { state: 'ready', preview: await getMachineMovePreview(here, name, id), id });
        } catch (e) {
          if ((e as { old?: boolean }).old) { if (active) setOldHere(true); return; }
          set(t.id, { state: 'failed', error: machineMoveErrorText(e) });
        }
      })();
    });
    return () => { active = false; };
    // Refeita ao trocar a lista de máquinas, ao pedir de novo e quando a lista vê uma máquina cair ou voltar.
  }, [here?.id, name, targetKey, offlineKey, retry]);

  const rows = targets.map((t, i) => {
    const state: Candidate = offline[i] ? { state: 'offline' } : candidates[keyOf(t.id, name)] ?? { state: 'loading' };
    const icon: IconName = tags[i]?.machine?.icon ? MACHINE_ICON_NAME[tags[i]!.machine!.icon] : 'Monitor';
    return { server: t, label: machineLabel(t, tags[i]), icon, state, ...machineMoveCandidate(state, open[i] ?? 0) };
  });
  const chosen = rows.find((r) => r.server.id === picked && r.selectable) ?? rows.find((r) => r.selectable) ?? null;
  const preview = chosen?.state.state === 'ready' ? chosen.state.preview : null;
  // Servidor de antes não leva o grupo nem os arquivos fora do git.
  const takesMore = !!preview?.ignored;

  const own = hereRows.find((r) => r.name === name);
  const members: Member[] = run ? run.members : [own, ...(own ? machineMoveCompanions(own, listedRows(hereRows) ?? NONE) : [])].map((r, slot) =>
    ({ name: r?.name ?? name, provider: r?.provider ?? 'claude', slot, working: r?.state === 'working' }));
  const slots = useRef(1);
  if (!run) slots.current = members.length;
  const companionKey = members.slice(1).map((r) => r.name).join('\n');
  const chosenId = chosen?.server.id ?? null;
  const machineId = chosen?.state.id ?? null;
  // A prévia das outras do grupo, só na máquina escolhida.
  useEffect(() => {
    if (!here || !chosenId || !machineId || !takesMore || !companionKey) return;
    for (const other of companionKey.split('\n')) {
      const key = keyOf(chosenId, other);
      if (asked.current.has(key)) continue;
      asked.current.add(key);
      const set = (value: Candidate) => { if (mounted.current) setCandidates((prev) => ({ ...prev, [key]: value })); };
      set({ state: 'loading' });
      getMachineMovePreview(here, other, machineId).then((ready) => set({ state: 'ready', preview: ready, id: machineId }), (e) => set({ state: 'failed', error: machineMoveErrorText(e) }));
    }
  }, [here?.id, chosenId, machineId, takesMore, companionKey, retry]);

  const stateOf = (member: Member): Candidate | null => (member.slot === 0 ? chosen?.state ?? null : chosenId ? candidates[keyOf(chosenId, member.name)] ?? { state: 'loading' } : null);
  const previewOf = (member: Member): MachineMovePreview | null => { const state = stateOf(member); return state?.state === 'ready' && machineMoveUsable(state.preview) ? state.preview : null; };
  const canJoin = (member: Member) => member.slot > 0 && takesMore && !!previewOf(member);
  const isOn = (member: Member) => member.slot === 0 || !!joined[member.name];
  const riders: MachineMoveRider[] = members.filter((r) => isOn(r) && (r.slot === 0 || takesMore)).flatMap((r) => { const ready = previewOf(r); return ready ? [{ name: r.name, preview: ready }] : []; });
  const chips = machineMoveChips(riders);
  const marked = (chip: MachineMoveChip) => chip.sendable && (marks[chip.key] ?? machineMoveStartsPicked(chip));
  const pickedKeys = new Set(chips.filter(marked).map((chip) => chip.key));
  const lighter = machineMoveLighter(riders, chips, pickedKeys);
  const pickedChips = chips.filter(marked);
  const excess = machineMoveExcess(lighter);
  const over = machineMoveOverRoom(lighter, pickedChips);
  const waiting = takesMore && members.some((r) => r.slot > 0 && isOn(r) && stateOf(r)?.state === 'loading');
  const settled = rows.length > 0 && rows.every((r) => r.state.state !== 'loading');
  const allFailed = settled && rows.every((r) => r.state.state === 'failed' || r.state.state === 'offline');

  // ---- A ida ----

  const thereRows = useSessions((s) => (run ? s.byServer.find((b) => b.server.id === run.serverId)?.sessions : undefined)) ?? NONE;
  useEffect(() => {
    if (!run) return;
    setSteps((prev) => Object.fromEntries(run.members.map((r) => [r.name, machineMoveStep(prev[r.name] ?? MACHINE_MOVE_WAITING, hereRows.find((row) => row.name === r.name),
      thereRows.some((row) => row.name === r.name), run.ids[r.name] ?? '')])));
  }, [run, hereRows, thereRows]);
  const stepOf = (member: Member) => steps[member.name] ?? MACHINE_MOVE_WAITING;
  const head = run ? machineMoveHeadline(run.members.map(stepOf), run.machine) : null;
  const end = head?.end ?? null;
  const good = end === 'all' || end === 'some';
  useEffect(() => { if (end === 'all') haptic.success(); else if (end) haptic.error(); }, [end]);

  const go = async () => {
    if (!here || !chosen?.state.id || !riders.length || sending || waiting || over || excess) return;
    setSending(true);
    setSendError('');
    try {
      const started = await startMachineMove(here, name, chosen.state.id, takesMore ? machineMoveLoad(riders, chips, pickedKeys) : undefined);
      if (!mounted.current) return;
      const going = members.filter((r) => riders.some((rider) => rider.name === r.name));
      const answers = new Map(started.others.map((other) => [other.session, other]));
      setSteps(Object.fromEntries(going.filter((r) => r.slot > 0 && !answers.get(r.name)?.id).map((r) => [r.name, machineMoveRefused(answers.get(r.name)?.refusal ?? null)])));
      setRun({ serverId: chosen.server.id, machine: chosen.label, members: going, files: pickedChips.length,
        ids: { [name]: started.id, ...Object.fromEntries(started.others.map((other) => [other.session, other.id ?? ''])) } });
      onGoing?.();
    } catch (e) {
      if (mounted.current) setSendError(machineMoveErrorText(e));
    } finally {
      if (mounted.current) setSending(false);
    }
  };

  // ---- De onde cada esfera sai ----

  const spots = useRef<Record<string, { x: number; y: number; width: number; height: number }>>({});
  const place = (key: string) => (event: LayoutChangeEvent) => { spots.current[key] = event.nativeEvent.layout; };
  const flown = useRef<Record<string, Point>>({});
  const join = (list: readonly Member[], on: boolean) => {
    haptic.selection();
    for (const member of list) {
      const grid = spots.current.cards, card = spots.current[`card:${member.name}`];
      if (grid && card) flown.current[member.name] = { x: grid.x + card.x + card.width / 2, y: grid.y + card.y + CARD_ORB_Y };
    }
    setJoined((prev) => ({ ...prev, ...Object.fromEntries(list.map((r) => [r.name, on])) }));
  };
  const mark = (chip: MachineMoveChip) => {
    haptic.selection();
    setSendError('');
    const grid = spots.current.chips, spot = spots.current[`chip:${chip.key}`];
    if (!marked(chip) && grid && spot) setFlight((prev) => ({ key: (prev?.key ?? 0) + 1, from: { x: grid.x + spot.x + 18, y: grid.y + spot.y + 18 } }));
    setMarks((prev) => ({ ...prev, [chip.key]: !marked(chip) }));
  };

  // ---- O que não dá para mostrar ----

  const notice = (text: string, action?: { label: string; onPress: () => void }) => (
    <View style={styles.notice}>
      <Text style={styles.noticeText} accessibilityRole="alert">{text}</Text>
      {action ? <Pressable onPress={action.onPress} accessibilityRole="button" style={styles.secondary}>
        <Text style={styles.secondaryText}>{action.label}</Text>
      </Pressable> : null}
    </View>
  );
  if (!here || (sessionGone && !run)) return notice(m.chat_sessao_encerrada());
  if (!targets.length) return notice(m.machine_move_empty());
  if (oldHere) return notice(m.machine_move_old_here({ machine: here.label }));
  if (allFailed && !run) {
    const error = (rows.find((r) => r.state.state === 'failed') ?? rows[0]!).text;
    return notice(m.machine_move_error({ error }), { label: m.machine_move_retry(), onPress: () => { setCandidates({}); setRetry((n) => n + 1); } });
  }

  const shown = (run ? rows.find((r) => r.server.id === run.serverId) : chosen) ?? rows[0]!;
  const placeOf = (r: (typeof rows)[number]): MovePlace => ({ id: r.server.id, name: r.label, icon: r.icon, line: r.text.split(' · ')[0]!, label: r.text, usable: r.selectable || !!run });
  const herePlace: MovePlace = { id: serverId, name: machineLabel(here, hereTag), icon: hereTag?.machine?.icon ? MACHINE_ICON_NAME[hereTag.machine.icon] : 'Laptop',
    line: m.machine_move_here(), label: m.machine_move_here(), usable: true };
  const orbs: MoveOrb[] = members.filter((r) => isOn(r) && (r.slot === 0 || !!run || canJoin(r))).map((r) => { const step = run ? stepOf(r) : MACHINE_MOVE_WAITING;
    return { name: r.name, provider: r.provider, slot: r.slot, from: flown.current[r.name] ?? null, part: step.part, sending: step.kind === 'sending' }; });
  const enter = (delay: number) => (still ? undefined : FadeInDown.duration(340).delay(delay).easing(OUT).withInitialValues({ transform: [{ translateY: 12 }] }));

  const noteOf = (member: Member): string => {
    const state = stateOf(member);
    if (state?.state === 'failed' || (state?.state === 'ready' && !machineMoveUsable(state.preview))) return m.machine_move_rider_refused();
    if (member.working) return m.machine_move_rider_working();
    if (state?.state !== 'ready') return m.machine_move_status_checking();
    const { conversation, bytes } = state.preview;
    return conversation.mode === 'summary' ? m.machine_move_rider_summary() : fmtBytes((conversation.bytes ?? 0) + bytes);
  };
  const group = !run && takesMore && members.length > 1;
  const free = members.filter(canJoin);
  const whole = free.length > 0 && free.every(isOn);
  const card = Math.floor((width - 2 * PAD - 2 * GAP) / 3);
  const visible = chips.filter((chip) => chip.shown);
  const folders = new Set(visible.map((chip) => chip.folder)).size;
  const faceOf = (chip: MachineMoveChip): { icon: IconName; note: string } => {
    const size = fmtBytes(chip.bytes), folder: IconName = chip.path.endsWith('/') ? 'Folder' : 'FileText';
    if (chip.hint === 'stays') return { icon: folder, note: `${size} · ${m.machine_move_hint_stays()}` };
    if (!chip.sendable) return { icon: folder, note: m.machine_move_hint_blocked() };
    if (chip.fresh) return { icon: folder, note: `${size} · ${m.machine_move_hint_fresh()}` };
    if (chip.hint === 'secret') return { icon: 'Key', note: m.machine_move_hint_secret() };
    return { icon: folder, note: chip.hint === 'rebuilt' ? `${size} · ${m.machine_move_hint_rebuilt()}` : size };
  };
  const git = preview ? machineMoveGitText(preview) : '';
  const lost = !preview ? [] : preview.ignored ? machineMoveLost(chips, pickedKeys) : preview.ignored_deleted;
  const left = preview && !preview.ignored ? machineMoveLeftText(preview.ignored_left) : null;
  const refusals = [...rows.filter((r) => !r.selectable && (r.state.state === 'failed' || r.state.state === 'ready')).map((r) => `${r.label}: ${r.text}`),
    ...(group ? members.slice(1).flatMap((r) => { const state = stateOf(r); const status = state && state.state !== 'loading' ? machineMoveCandidate(state, 0) : null;
      return status && !status.selectable ? [`${r.name}: ${status.text}`] : []; }) : [])];
  const warnings = [...new Set(riders.flatMap((rider) => machineMoveWarnings(rider.preview)))];
  const weight = machineMoveWeight(lighter, pickedChips);
  const blocked = !riders.length || over || excess > 0 || waiting;
  const button: { look: Look; label: string; onPress?: () => void } = run
    ? good ? { look: 'plain', label: m.machine_move_open_there({ machine: run.machine }), onPress: () => onOpen(run.serverId, (run.members.find((r) => stepOf(r).kind === 'done') ?? run.members[0]!).name) }
      : { look: 'quiet', label: end ? m.native_close() : m.machine_move_leave_taking(), onPress: onDone }
    : sending ? { look: 'busy', label: m.native_machine_move_starting() }
      : { look: blocked ? 'off' : 'accent', onPress: blocked ? undefined : () => void go(),
        label: riders.length > 1 ? m.machine_move_take({ n: riders.length, machine: shown.label }) : m.machine_move_go_to({ machine: shown.label }) };

  return <>
    <ScrollView onLayout={(event) => setWidth(event.nativeEvent.layout.width)} contentContainerStyle={{ paddingBottom: footHeight + theme.base.space[2] }}>
      <Glow color={theme.tokens.accent.base} on={!good} />
      <Glow color={theme.tokens.status.success} on={good} />
      <MoveStage here={herePlace} there={placeOf(shown)} others={rows.filter((r) => r !== shown).map(placeOf)} route={preview?.route ? ROUTE_TEXT[preview.route]() : null} orbs={orbs}
        slots={slots.current} files={run ? run.files : pickedChips.length} flight={flight} going={!!run} done={good} width={width} clock={clock}
        onPick={run || sending ? undefined : (id) => { haptic.selection(); setSendError(''); setPicked(id); }} />
      {run && head ? <Animated.View key="going" entering={enter(180)} style={styles.body}>
        <View style={styles.headline} accessible accessibilityLiveRegion="polite" accessibilityLabel={`${head.title}. ${head.sub}`}>
          <Text style={[styles.title, { color: c.text }]}>{head.title}</Text>
          <Text style={[styles.sub, { color: c.muted }]}>{head.sub}</Text>
        </View>
        <View style={styles.steps}>{run.members.map((r) => <StepRow key={r.name} provider={r.provider} name={r.name} step={stepOf(r)} machine={run.machine} />)}</View>
      </Animated.View> : <>
        {preview ? <Animated.View entering={enter(650)} style={styles.git}>
          <Icon name="GitBranch" size={15} color={c.faint} />
          <Text numberOfLines={1} style={[styles.branch, { color: c.text }]}>{preview.branch ?? m.machine_move_detached()}</Text>
          {git ? <Text numberOfLines={1} style={[styles.small, { color: c.muted }]}>· {git}</Text> : null}
        </Animated.View> : null}
        {group ? <>
          <Animated.View entering={enter(750)} style={styles.section}>
            <Heading text={m.machine_move_who()}>
              <View style={styles.whole}>
                <Text style={[styles.wholeText, { color: c.text }]}>{m.machine_move_whole_group()}</Text>
                <Switch value={whole} disabled={!free.length || sending} accessibilityLabel={m.machine_move_whole_group()} trackColor={{ true: c.accent }} onValueChange={(on) => join(free, on)} />
              </View>
            </Heading>
          </Animated.View>
          <Animated.View entering={enter(820)} onLayout={place('cards')} style={styles.cards}>
            {members.map((r) => <RiderCard key={r.name} provider={r.provider} name={r.name} note={noteOf(r)} on={isOn(r) && (r.slot === 0 || canJoin(r))} width={card} onLayout={place(`card:${r.name}`)}
              onPress={canJoin(r) && !sending ? () => join([r], !isOn(r)) : undefined} />)}
          </Animated.View>
        </> : null}
        {visible.length ? <>
          <Animated.View entering={enter(1000)} style={styles.section}>
            <Heading text={m.machine_move_outside()}><Text style={[styles.small, { color: c.muted }]}>{m.machine_move_outside_touch()}</Text></Heading>
          </Animated.View>
          <Animated.View entering={enter(1040)} onLayout={place('chips')} style={styles.chips}>
            {(more ? visible : visible.slice(0, CHIPS)).map((chip) => { const path = chip.path.replace(/\/$/, '');
              return <FileChip key={chip.key} {...faceOf(chip)} name={folders > 1 ? `${chip.session} · ${path}` : path} on={marked(chip)} onLayout={place(`chip:${chip.key}`)}
                onPress={sending || !chip.sendable ? undefined : () => mark(chip)} />; })}
            {visible.length > CHIPS ? <Pressable accessibilityRole="button" onPress={() => setMore(!more)} hitSlop={4} style={styles.more}>
              <Text style={[styles.small, { color: c.accentText }]}>{more ? m.machine_move_outside_less() : m.machine_move_outside_more({ n: visible.length - CHIPS })}</Text>
            </Pressable> : null}
          </Animated.View>
        </> : null}
        <View style={styles.notes}>
          {excess ? <Text style={styles.warn} accessibilityRole="alert">{m.machine_move_excess({ size: fmtBytes(excess), machine: shown.label })}</Text>
            : over ? <Text style={styles.warn} accessibilityRole="alert">{m.machine_move_outside_room({ machine: shown.label })}</Text> : null}
          {lost.length ? <Text style={styles.danger}>{m.machine_move_deleted({ files: lost.join(', ') })}</Text> : null}
          {machineMoveFolderStays(chips, pickedKeys) ? <Text style={styles.help}>{m.machine_move_folder_stays()}</Text> : null}
          {left ? <Text style={styles.help}>{left}</Text> : null}
          {preview?.ignored?.length && preview.files_room === null ? <Text style={styles.help}>{m.machine_move_outside_old({ machine: shown.label })}</Text> : null}
          {preview?.clone ? <Text style={styles.help}>{m.native_machine_move_clone_note()}</Text> : null}
          {warnings.map((text) => <Text key={text} style={styles.help}>{text}</Text>)}
          {refusals.map((text) => <Text key={text} style={styles.warn}>{text}</Text>)}
        </View>
      </>}
    </ScrollView>
    <View onLayout={(event) => setFootHeight(event.nativeEvent.layout.height)} style={[styles.foot, { paddingBottom: insets.bottom + theme.base.space[4], backgroundColor: theme.tokens.bg.base }]}>
      {!run && riders.length ? <View style={styles.weight}>
        <WeightBar {...weight} />
        <View style={styles.weightLine}>
          <Text style={[styles.small, styles.weightText, { color: c.muted }]}>{machineMoveWeightText(lighter)}</Text>
          <Text style={[styles.total, { color: c.text }]}>{fmtBytes(weight.total)}</Text>
        </View>
      </View> : null}
      {sendError ? <Text style={styles.danger} accessibilityRole="alert">{sendError}</Text> : null}
      <FootButton {...button} />
    </View>
  </>;
}

type Look = 'off' | 'accent' | 'busy' | 'quiet' | 'plain';

/** O botão do pé: o mesmo do começo ao fim, com a cor e o texto trocando por cima. */
function FootButton({ look, label, onPress }: { look: Look; label: string; onPress?: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const ramp = useAccentRamp();
  const still = useReducedMotion();
  const color = look === 'accent' ? theme.ink.onAction : look === 'busy' ? c.accentText : look === 'plain' ? theme.tokens.text.inverse : look === 'off' ? c.faint : c.muted;
  return <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ disabled: !onPress, busy: look === 'busy' }} disabled={!onPress} onPress={onPress}
    style={({ pressed }) => [styles.button, { backgroundColor: theme.tokens.fillSubtle, transform: [{ scale: pressed ? 0.97 : 1 }] }]}>
    <Reveal on={look === 'accent'} from={1} style={StyleSheet.absoluteFill}><LinearGradient colors={ramp} style={styles.flex} /></Reveal>
    <Reveal on={look === 'busy'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: c.accentDim }]} />
    <Reveal on={look === 'plain'} from={1} style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.text.primary }]} />
    <Animated.View key={label} entering={still ? undefined : FadeInDown.duration(220).easing(OUT).withInitialValues({ transform: [{ translateY: 5 }] })} style={styles.buttonFace}>
      {look === 'busy' ? <ActivityIndicator color={color} /> : null}
      <Text numberOfLines={1} style={[look === 'quiet' ? styles.quiet : styles.buttonText, { color }]}>{label}</Text>
    </Animated.View>
  </Pressable>;
}

/** O clarão no alto: a cor do destaque, e verde quando chegou. */
function Glow({ color, on }: { color: string; on: boolean }) {
  const light = useTo(on ? 1 : 0, 400);
  const anim = useAnimatedStyle(() => ({ opacity: light.value }));
  return <Animated.View pointerEvents="none" style={[styles.glow, anim]}><LinearGradient colors={[withAlpha(color, 0.18), withAlpha(color, 0)]} style={styles.flex} /></Animated.View>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  glow: { position: 'absolute', left: 0, right: 0, top: 0, height: MOVE_STAGE_HEIGHT + 100 },
  body: { paddingHorizontal: PAD },
  section: { paddingHorizontal: PAD },
  git: { height: 20, paddingHorizontal: PAD, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5] },
  branch: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  small: { flexShrink: 1, fontSize: theme.base.text.xs },
  whole: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  wholeText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  cards: { marginHorizontal: PAD, flexDirection: 'row', flexWrap: 'wrap', gap: GAP },
  chips: { marginHorizontal: PAD, flexDirection: 'row', flexWrap: 'wrap', gap: GAP },
  more: { minHeight: 36, paddingHorizontal: theme.base.space[3], justifyContent: 'center' },
  notes: { paddingHorizontal: PAD, paddingTop: theme.base.space[3], gap: theme.base.space[1] },
  warn: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.status.warning },
  danger: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.status.error },
  help: { fontSize: theme.base.text.xs, lineHeight: 18, color: theme.tokens.text.muted },
  headline: { alignItems: 'center', gap: theme.base.space[1.5], paddingBottom: theme.base.space[4] },
  title: { textAlign: 'center', fontSize: theme.base.text.xl, lineHeight: 27, fontWeight: theme.base.weight.semibold },
  sub: { textAlign: 'center', fontSize: theme.base.text.xs },
  steps: { gap: GAP },
  foot: { position: 'absolute', left: 0, right: 0, bottom: 0, paddingHorizontal: PAD, paddingTop: theme.base.space[3], gap: theme.base.space[3] },
  weight: { gap: theme.base.space[2] },
  weightLine: { flexDirection: 'row', alignItems: 'flex-start', justifyContent: 'space-between', gap: theme.base.space[3] },
  weightText: { flex: 1 },
  total: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  button: { height: 52, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  buttonFace: { flex: 1, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3] },
  buttonText: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  quiet: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  notice: { padding: theme.base.space[4], gap: theme.base.space[3] },
  noticeText: { fontSize: theme.base.text.base, color: theme.tokens.text.secondary },
  secondary: {
    minHeight: 44, alignSelf: 'flex-start', paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg,
    borderColor: theme.tokens.border.default, justifyContent: 'center',
  },
  secondaryText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
}));
