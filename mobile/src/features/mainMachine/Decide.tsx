import { useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, BackHandler, Keyboard, Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import Animated, { cancelAnimation, Easing, FadeIn, FadeInDown, FadeOut, useAnimatedStyle, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { scheduleOnRN } from 'react-native-worklets';
import {
  decisionCards, decisionCardTitle, decisionCardWhere, decisionChoiceText, decisionHint, decisionLineDetail, decisionLineTitle, decisionOf, decisionPicked, decisionSummary, joinList,
  mainMachineCannotUndo, mainMachineDifferences, mainMachineName, mainMachineProgress, ownUpdatableServers, translateConfigSyncTextsForServer,
  type DecisionCard, type DecisionChoice, type DecisionChoices, type DecisionEffect, type DecisionItem, type DecisionKind, type DecisionLine, type DifferenceGroup, type MainMachineBatch, type MainMachineReads, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { getLocale } from '@hangar/core/src/paraglide/runtime';
import { useServers } from '../../stores/servers';
import { misturar } from '../../theme/paleta';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Notice } from '../machines/parts';
import { GhostButton, MainButton } from './Buttons';
import { Glow, useMachineIcons } from './MainMachineGate';
import { DECIDE_HEIGHT, DecideStage, IN_OUT, OUT, SHRINK_MS, STAGE_HEIGHT, TRIP_MS, useClock, type DecideStop, type StageBadge } from './Stage';
import {
  batchOf, closeDecision, movingSince, pickCard, pickItem, runDecision, runProgress, tapStates, undoDecision, undoState, useMainMachine, useMainMachineFollow, type LineProgress, type RunProgress, type TapState,
} from './store';

const SHEET = Easing.bezierFn(0.32, 0.72, 0, 1);
const MAX_WIDTH = 560;
const WAIT_READ_MS = 5_000;
const BUSY_READ_MS = 1_000;
/** A escolha fica à vista um instante antes de o item fechar. */
const CLOSE_ITEM_MS = 450;
export const GROUP_ICON: Record<DifferenceGroup, IconName> = { skills: 'Blocks', plugins: 'Puzzle', agents: 'Bot', keys: 'Key', other: 'SlidersHorizontal' };
const CARD_ICON: Record<DecisionKind, IconName> = { ...GROUP_ICON, from_main: 'Send', different: 'GitCompare' };
const EFFECT_ICON: Record<DecisionEffect, IconName> = { enter: 'Download', remove: 'Trash2', change: 'GitCompare', stay: 'MapPin' };

/** O que foi confirmado, do jeito que a tela de decidir e a página Máquinas mostram. */
export function useDecisionRun() {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const run = useMainMachine((s) => s.run);
  const taps = useMainMachine((s) => s.taps);
  const undo = useMainMachine((s) => s.undo);
  const progress = useMemo(() => run && runProgress(run, tapStates(servers, reads, taps)), [run, servers, reads, taps]);
  const seen = useMemo(() => batchOf(servers, reads, run, undo), [servers, reads, run, undo]);
  const { undone, batch } = undoState(run, undo, seen);
  const undoError = !undo || undone === 'undoing' || undone === 'undone' ? '' : undo.error || (undone === 'failed' ? m.main_machine_decide_undo_failed({ main: mainMachineName(servers, reads) }) : '');
  return { servers, reads, run, progress, undo, batch, undone, undoError, since: movingSince(run, progress, undo, undone) };
}

/** Antes de qualquer cópia, a pessoa diz o que fazer com cada coisa que não está igual. Fica por cima de tudo, como a escolha da principal. */
export function DecideOverlay() {
  const deciding = useMainMachine((s) => s.deciding);
  return deciding ? <Decide fromGate={deciding === 'gate'} /> : null;
}

function Decide({ fromGate }: { fromGate: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const { width, height, fontScale } = useWindowDimensions();
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  const clock = useClock(!still && !away);
  const { servers, reads, run, progress, undone, undoError, batch, since } = useDecisionRun();
  const choices = useMainMachine((s) => s.choices);
  // O resumo é do que a pessoa viu ao pedi-lo: o que chegar depois não entra no que ela confirma, e continua para decidir.
  const [review, setReview] = useState<{ cards: DecisionCard[]; choices: DecisionChoices } | null>(null);
  const [open, setOpen] = useState<DecisionKind | null>(null);
  // Escolhendo, uma falta de resposta não tira da tela o que a pessoa está vendo.
  useMainMachineFollow(!away, since === null ? WAIT_READ_MS : BUSY_READ_MS, !run);

  const main = useMemo(() => mainMachineName(servers, reads), [servers, reads]);
  const cards = useMemo(() => decisionCards(mainMachineDifferences(servers, reads), main), [servers, reads, main]);
  const lines = useMemo(() => (review ? decisionSummary(review.cards, review.choices) : decisionSummary(cards, choices)), [review, cards, choices]);
  const old = useMemo(() => mainMachineCannotUndo(servers, reads), [servers, reads]);
  const own = useMemo(() => ownUpdatableServers(servers).map((server) => reads[server.id]), [servers, reads]);

  // ---- Entrada e saída ----
  const lift = useSharedValue(still || fromGate ? 0 : 1);
  const leaving = useRef(false);
  useEffect(() => {
    Keyboard.dismiss();
    lift.value = still || fromGate ? 0 : withTiming(0, { duration: 550, easing: SHEET });
  }, [lift, still, fromGate]);
  const leaveThen = (after?: () => void) => {
    if (leaving.current) return;
    leaving.current = true;
    const close = () => { closeDecision(); after?.(); };
    if (still) { close(); return; }
    lift.value = withTiming(1, { duration: 450, easing: SHEET }, () => { scheduleOnRN(close); });
  };
  const leave = () => leaveThen();
  const slide = useAnimatedStyle(() => ({ transform: [{ translateY: lift.value * height }] }));

  // ---- Fases ----
  // O resultado só aparece depois da primeira viagem do ícone, por mais rápido que o servidor termine.
  const [, land] = useState(0);
  const landing = !!run && run.cargo.length > 0 && !still && Date.now() - run.at < TRIP_MS;
  useEffect(() => {
    if (!landing || !run) return;
    const timer = setTimeout(() => land((n) => n + 1), run.at + TRIP_MS - Date.now());
    return () => clearTimeout(timer);
  }, [landing, run]);
  const phase = !run ? (review ? 'review' as const : 'choose' as const)
    : undone && undone !== 'failed' ? undone
      : progress?.state === 'sending' || landing ? 'doing' as const : progress?.state === 'failed' ? 'missed' as const : 'done' as const;
  const undoable = !!batch?.undoable && !!run?.batch && (phase === 'done' || phase === 'missed' || phase === 'partial');
  const reading = !cards.length && own.some((read) => !read || (read.state === 'ok' && !read.view.compared));
  const unread = !cards.length && !reading && own.some((read) => read?.state !== 'ok');

  const [title, body] = ((): [string, string] => {
    switch (phase) {
      case 'choose': return cards.length ? [cards.some((card) => card.kind !== 'from_main' && card.kind !== 'different') ? m.main_machine_decide_title({ main }) : m.main_machine_decide_title_other(), m.main_machine_decide_body()]
        : reading ? [m.main_machine_reading(), ''] : unread ? [m.main_machine_decide_pending(), m.main_machine_err_no_answer()] : [m.main_machine_all_equal(), m.main_machine_equal_body()];
      case 'review': return [m.main_machine_decide_summary_title(), m.main_machine_decide_summary_body()];
      case 'doing': return [m.main_machine_decide_doing(), m.main_machine_copying_body()];
      case 'done': return [m.main_machine_decide_done(), doneBody(servers, reads, undoable)];
      case 'missed': return [m.main_machine_decide_partial(), m.main_machine_decide_partial_body()];
      case 'undoing': return [m.main_machine_decide_undoing(), m.main_machine_copying_body()];
      case 'partial': return [m.main_machine_decide_undo_partial(), undoneBody(batch)];
      default: return [m.main_machine_decide_undone(), undoneBody(batch)];
    }
  })();
  useEffect(() => { AccessibilityInfo.announceForAccessibility(`${title}. ${body}`); }, [title, body]);
  useEffect(() => { if (undoError && run) { haptic.error(); AccessibilityInfo.announceForAccessibility(undoError); } }, [undoError, run]);
  const was = useRef(phase);
  useEffect(() => {
    if (was.current === 'doing' && phase === 'done') haptic.success();
    if (was.current === 'doing' && phase === 'missed') haptic.error();
    if (was.current === 'undoing' && phase === 'undone') haptic.success();
    was.current = phase;
  }, [phase]);

  const back = useRef(leave);
  back.current = () => { if (phase === 'review') setReview(null); else leave(); };
  useEffect(() => {
    const listener = BackHandler.addEventListener('hardwareBackPress', () => { back.current(); return true; });
    return () => listener.remove();
  }, []);
  const scroll = useRef<ScrollView>(null);
  const view = phase === 'choose' || phase === 'review' ? phase : 'result';
  useEffect(() => { scroll.current?.scrollTo({ y: 0, animated: false }); }, [view]);

  const go = () => {
    haptic.selection();
    // Nada muda além de deixar como está: não há o que conferir nem o que esperar.
    if (lines.every((line) => line.effect === 'stay')) { leaveThen(() => { void runDecision(cards, choices); }); return; }
    setReview({ cards, choices });
  };
  const confirm = () => { if (!review) return; haptic.selection(); setReview(null); void runDecision(review.cards, review.choices); };
  const undo = () => { if (run?.batch) { haptic.selection(); void undoDecision(run.batch); } };

  // ---- Palco ----
  const column = Math.min(width, MAX_WIDTH);
  const stage = useStage(progress, batch, phase === 'undone' || phase === 'done' || phase === 'missed' || phase === 'partial' ? phase : null);
  // Letra grande ou tela baixa: o palco sai, e só os botões ficam fora da rolagem.
  const roomy = height / Math.max(1, fontScale) >= 640;
  const shrink = useSharedValue(still || !fromGate || !roomy ? 1 : 0);
  useEffect(() => {
    shrink.value = still ? 1 : withTiming(1, { duration: SHRINK_MS, easing: IN_OUT });
    return () => cancelAnimation(shrink);
  }, [shrink, still]);
  // O palco encolhe de verdade numa vez só; quem anda é o texto, que ocupa o lugar dele.
  const rise = useAnimatedStyle(() => ({ transform: [{ translateY: (1 - shrink.value) * (STAGE_HEIGHT - DECIDE_HEIGHT) }] }));
  // Vindo da escolha, os cartões esperam o texto sair do lugar deles.
  const settled = useRef(!fromGate);
  useEffect(() => {
    const timer = setTimeout(() => { settled.current = true; }, SHRINK_MS);
    return () => clearTimeout(timer);
  }, []);
  const entering = still ? undefined : FadeIn.duration(220).delay(150);
  const exiting = still ? undefined : FadeOut.duration(180);

  const heading = <Animated.View style={[styles.text, rise]}>
    <Animated.View key={title} entering={still ? undefined : FadeInDown.duration(350).easing(OUT).withInitialValues({ transform: [{ translateY: 8 }] })} exiting={exiting}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
      {body ? <Text style={[styles.body, { color: c.muted }]}>{body}</Text> : null}
    </Animated.View>
  </Animated.View>;

  return <Animated.View accessibilityViewIsModal style={[StyleSheet.absoluteFill, { backgroundColor: theme.tokens.bg.base }, slide]}>
    <View pointerEvents="none" style={styles.glow}><Glow clock={clock} color={theme.tokens.accent.base} steady={fromGate} /></View>
    <View style={[styles.column, { width: column, paddingTop: Math.max(insets.top - 8, theme.base.space[3]) }]}>
      {roomy ? <><DecideStage {...stage} moving={phase === 'doing' && !away} width={column} shrink={shrink} />{heading}</> : null}
      <View style={styles.flex}>
        <ScrollView ref={scroll} style={styles.flex} contentContainerStyle={styles.scroll} alwaysBounceVertical={false}>
          {roomy ? null : heading}
          <Animated.View key={view} entering={entering} exiting={exiting} style={styles.list}>
            {phase === 'choose' ? cards.map((card, index) => <Entrance key={card.kind} index={index} still={still} lead={settled.current ? 150 : 450}>
              <ChoiceCard card={card} choices={choices} main={main} servers={servers} open={open === card.kind} onOpen={() => { haptic.selection(); setOpen((now) => (now === card.kind ? null : card.kind)); }} />
            </Entrance>) : null}
            {phase === 'review' ? <>
              {lines.map((line, index) => <Entrance key={line.effect} index={index} still={still}><LineCard line={line} state="waiting" /></Entrance>)}
              {old.length ? <Notice text={m.main_machine_decide_summary_no_undo({ machines: joinList(old) })} /> : null}
            </> : null}
            {phase === 'doing' || phase === 'done' || phase === 'missed' ? progress?.lines.map((line) => <ProgressCard key={line.line.effect} progress={line} landing={landing} />) : null}
            {run && batch?.failures.map((one) => <Notice key={`${one.server}:${one.entry}`} error text={undoFailureText(one)} />)}
          </Animated.View>
        </ScrollView>
        <LinearGradient pointerEvents="none" colors={[withAlpha(theme.tokens.bg.base, 0), theme.tokens.bg.base]} style={styles.fade} />
      </View>
      <View style={[styles.foot, { paddingBottom: Math.max(insets.bottom, theme.base.space[4]) }]}>
        {undoError && run ? <Notice error text={undoError} /> : null}
        <View style={styles.actions}>
          {phase === 'choose' ? cards.length ? <MainButton label={m.main_machine_continue()} look="accent" onPress={go} /> : <MainButton label={m.main_machine_decide_finish()} look="plain" onPress={leave} />
            : phase === 'review' ? <MainButton label={m.main_machine_decide_confirm()} look="accent" onPress={confirm} />
              : phase === 'doing' || phase === 'undoing' ? <MainButton label={title} look="busy" />
                : <MainButton label={m.main_machine_decide_finish()} look="plain" onPress={() => { haptic.selection(); leave(); }} />}
        </View>
        <View style={[styles.actions, styles.second]}>
          {undoable ? <GhostButton label={m.main_machine_decide_undo()} onPress={undo} />
            : phase === 'choose' && cards.length ? <TextButton label={m.main_machine_decide_later()} onPress={leave} />
              : phase === 'review' ? <TextButton label={m.main_machine_decide_back()} onPress={() => setReview(null)} />
                : phase === 'doing' || phase === 'undoing' ? <TextButton label={m.native_close()} onPress={leave} /> : null}
        </View>
      </View>
    </View>
  </Animated.View>;
}

/** O que dizer do que foi feito, com as desligadas que ainda vão receber. */
export function doneBody(servers: readonly Server[], reads: MainMachineReads, undoable = false): string {
  const off = mainMachineProgress(servers, reads, null, []).machines.filter((machine) => machine.role === 'receives' && machine.state === 'later').map((machine) => machine.name);
  const later = !off.length ? '' : (off.length === 1 ? m.main_machine_decide_done_later_one : m.main_machine_decide_done_later_many)({ machines: joinList(off) });
  return [later, undoable ? m.main_machine_decide_done_body() : ''].filter(Boolean).join(' ') || m.main_machine_decide_done_body_final();
}

/** O que dizer do que foi desfeito, com as máquinas que só desfazem quando ligarem. */
export const undoneBody = (batch: MainMachineBatch | null): string =>
  (batch?.later.length ? m.main_machine_decide_undone_later({ machines: joinList(batch.later) }) : batch?.state === 'partial' ? m.main_machine_decide_partial_body() : m.main_machine_decide_undone_body());

export const undoFailureText = ({ name, label, reason, detail }: MainMachineBatch['failures'][number]): string => [`${label}. ${name}: ${reason}`, detail].filter(Boolean).join('\n');

/** A principal no meio, uma máquina de cada lado e, com mais, as outras juntas. */
function useStage(progress: RunProgress | null, batch: MainMachineBatch | null, ended: 'undone' | 'done' | 'missed' | 'partial' | null) {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const run = useMainMachine((s) => s.run);
  const failed = useMainMachine((s) => s.failed);
  const remembered = useMainMachine((s) => s.remembered);
  const taps = useMainMachine((s) => s.taps);
  const machines = useMemo(() => mainMachineProgress(servers, reads, remembered, failed).machines.filter((machine) => machine.role !== 'apart'), [servers, reads, remembered, failed]);
  const icons = useMachineIcons(useMemo(() => machines.map((machine) => machine.server), [machines]));
  return useMemo(() => {
    const states: Record<string, TapState> = ended === 'missed' ? tapStates(servers, reads, taps) : {};
    const troubled = new Set([...Object.values(states).flatMap((one) => one.failures.map((failure) => failure.server)), ...(batch?.failures ?? []).map((failure) => failure.server)]);
    const badgeOf = (list: typeof machines): StageBadge => (!ended ? null : list.some((machine) => troubled.has(machine.server)) ? 'warn'
      : list.some((machine) => machine.state === 'later') ? 'later' : 'ok');
    const stop = (machine: (typeof machines)[number]): DecideStop => ({ id: machine.server, name: machine.name, icon: icons[machine.server] ?? 'Monitor', badge: badgeOf([machine]) });
    const main = machines.find((machine) => machine.role === 'main');
    const rest = machines.filter((machine) => machine !== main);
    const others: DecideStop[] = rest.length > 2
      ? [stop(rest[0]), { id: 'rest', name: joinList(rest.slice(1).map((machine) => machine.name)), icon: 'Layers', badge: badgeOf(rest.slice(1)) }] : rest.map(stop);
    const placeOf = (server: string) => (!server ? null : others.some((one) => one.id === server) ? server : 'rest');
    return {
      main: main ? stop(main) : { id: '', name: mainMachineName(servers, reads), icon: 'Monitor' as const, badge: null },
      others, cargo: progress && run ? run.cargo.map(({ group, server }) => ({ icon: GROUP_ICON[group], from: placeOf(server) })) : [],
    };
  }, [machines, icons, servers, reads, taps, batch, ended, progress, run]);
}

/** Um depois do outro, só na primeira vez. */
function Entrance({ index, still, lead = 150, children }: { index: number; still: boolean; lead?: number; children: ReactNode }) {
  return <Animated.View entering={still ? undefined : FadeInDown.duration(420).delay(lead + index * 80).easing(OUT).withInitialValues({ transform: [{ translateY: 14 }] })}>{children}</Animated.View>;
}

function TextButton({ label, onPress }: { label: string; onPress: () => void }) {
  const c = useSettingsColors();
  return <Pressable accessibilityRole="button" accessibilityLabel={label} onPress={onPress} style={({ pressed }) => [styles.textButton, { transform: [{ scale: pressed ? 0.97 : 1 }] }]}>
    <Text style={[styles.textButtonText, { color: c.muted }]}>{label}</Text>
  </Pressable>;
}

// ---- Escolher ----

/** O que já foi traduzido nesta abertura do app, por idioma e texto. */
const translated = new Map<string, string>();

/** As descrições no idioma da tela, pedidas só para a lista aberta. Até chegarem, e se não chegarem, vale o original. */
export function useAbouts(server: Server | undefined, texts: readonly string[]): { of: (text: string) => string; error: string } {
  const lang = getLocale() === 'en' ? 'en' : 'pt';
  const [error, setError] = useState('');
  const [, redraw] = useState(0);
  const keyOf = (text: string) => `${lang}:${text}`;
  const missing = [...new Set(texts.filter((text) => text && !translated.has(keyOf(text))))];
  const wanted = JSON.stringify(missing);
  useEffect(() => {
    const list: string[] = JSON.parse(wanted);
    if (!server || !list.length) return;
    const controller = new AbortController();
    translateConfigSyncTextsForServer(server, list, lang, controller.signal).then((reply) => {
      list.forEach((text, index) => translated.set(`${lang}:${text}`, reply.texts?.[index] || text));
      if (controller.signal.aborted) return;
      setError(reply.error || '');
      redraw((n) => n + 1);
    }).catch((failure: unknown) => {
      // 404: o Hangar de lá não traduz, e o original já está na tela.
      if (controller.signal.aborted || (failure as { status?: number } | null)?.status === 404) return;
      setError(failure instanceof Error ? failure.message : String(failure));
    });
    return () => controller.abort();
  }, [server?.id, wanted, lang]);
  return { of: (text) => translated.get(keyOf(text)) ?? text, error };
}

function ChoiceCard({ card, choices, main, servers, open, onOpen }: {
  card: DecisionCard; choices: DecisionChoices; main: string; servers: readonly Server[]; open: boolean; onOpen: () => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const reads = useMainMachine((s) => s.reads);
  const [item, setItem] = useState<string | null>(null);
  const translator = servers.find((server) => reads[server.id]?.state === 'ok');
  const abouts = useAbouts(translator, open ? card.items.map(({ difference }) => difference.about) : []);
  const title = decisionCardTitle(card, main);
  const where = decisionCardWhere(card);
  const picked = decisionPicked(card, choices);
  return <View style={[styles.card, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
    <Pressable accessibilityRole="button" accessibilityLabel={[title, where, m.main_machine_decide_see()].filter(Boolean).join('. ')} accessibilityState={{ expanded: open }} onPress={onOpen} style={styles.header}>
      <View style={[styles.icon, { backgroundColor: c.accentDim }]}><Icon name={CARD_ICON[card.kind]} size={19} color={c.accentText} /></View>
      <View style={styles.texts}>
        <Text style={[styles.strong, { color: c.text }]}>{title}</Text>
        {where ? <Text style={[styles.small, { color: c.muted }]}>{where}</Text> : null}
      </View>
      <Text style={[styles.small, { color: c.muted }]}>{m.main_machine_decide_see()}</Text>
      <DisclosureChevron open={open} size={17} color={c.muted} />
    </Pressable>
    {card.options.length > 1 ? <Segments label={title} value={picked} onPick={(choice) => pickCard(card.kind, choice)}
      options={card.options.map((choice) => ({ choice, text: decisionChoiceText(card.kind, choice, main) }))} /> : null}
    <Text accessibilityLiveRegion="polite" style={[styles.small, styles.hint, { color: c.muted }]}>{decisionHint(card, choices, main)}</Text>
    {open ? <Animated.View entering={still ? undefined : FadeIn.duration(220)}>
      {card.items.map((one) => <ItemRow key={one.difference.entry} card={card} item={one} choices={choices} main={main} about={abouts.of(one.difference.about)}
        open={item === one.difference.entry} onOpen={(on) => setItem((now) => (on ? one.difference.entry : now === one.difference.entry ? null : now))} />)}
      {abouts.error ? <Text accessibilityLiveRegion="polite" style={[styles.small, styles.hint, { color: c.muted }]}>{m.shared_config_translate_failed({ error: abouts.error })}</Text> : null}
    </Animated.View> : null}
  </View>;
}

function ItemRow({ card, item, choices, main, about, open, onOpen }: {
  card: DecisionCard; item: DecisionItem; choices: DecisionChoices; main: string; about: string; open: boolean; onOpen: (open: boolean) => void;
}) {
  const c = useSettingsColors();
  const still = useReducedMotion();
  const { entry, name } = item.difference;
  const value = decisionOf(card, item, choices);
  const text = decisionChoiceText(card.kind, value, main, item);
  const mine = value !== decisionOf(card, item, { ...choices, items: {} });
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const pick = (choice: DecisionChoice) => {
    pickItem(entry, choice);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => onOpen(false), CLOSE_ITEM_MS);
  };
  const label = m.main_machine_decide_item_choice({ name });
  // Sem quem diga o que faz, ao menos onde está.
  const small = about || (card.kind === 'from_main' ? '' : joinList(item.versions.flatMap(({ machines }) => machines)));
  return <View style={[styles.item, { borderColor: c.border }, open && { backgroundColor: withAlpha(c.accent, 0.07) }]}>
    <View style={styles.itemRow}>
      <View style={styles.texts}>
        <Text style={[styles.itemName, { color: c.text }]}>{name}</Text>
        {small ? <Text numberOfLines={2} style={[styles.small, { color: c.muted }]}>{small}</Text> : null}
      </View>
      {item.options.length > 1 ? <Pressable accessibilityRole="button" accessibilityLabel={label} accessibilityValue={{ text }} accessibilityState={{ expanded: open }}
        onPress={() => { haptic.selection(); clearTimeout(timer.current); onOpen(!open); }} style={styles.chipTouch}>
        <View style={[styles.chip, { backgroundColor: mine ? c.accentDim : c.hover }]}>
          <Text numberOfLines={2} style={[styles.chipText, { color: mine ? c.accentText : c.text }]}>{text}</Text>
          <DisclosureChevron open={open} size={13} color={mine ? c.accentText : c.muted} />
        </View>
      </Pressable> : null}
    </View>
    {open ? <Animated.View entering={still ? undefined : FadeIn.duration(180)} style={styles.itemChoices}>
      <Segments label={label} value={value} onPick={pick} options={item.options.map((choice) => ({ choice, text: decisionChoiceText(card.kind, choice, main, item) }))} />
    </Animated.View> : null}
  </View>;
}

/** Com mais que isto não cabe lado a lado: uma embaixo da outra. */
const SIDE_BY_SIDE = 3;
/** Texto comprido leva um pedaço maior da barra. */
const share = (text: string): number => 1 + Math.max(0, text.length - 12) * 0.045;

/** Uma escolha entre poucas: a marca escorrega até a tocada. */
function Segments({ label, options, value, onPick }: {
  label: string; options: readonly { choice: DecisionChoice; text: string }[]; value: DecisionChoice; onPick: (choice: DecisionChoice) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const [width, setWidth] = useState(0);
  const stacked = options.length > SIDE_BY_SIDE;
  const shares = options.map(({ text }) => share(text));
  const total = shares.reduce((sum, one) => sum + one, 0);
  const at = Math.max(0, options.findIndex(({ choice }) => choice === value));
  const start = shares.slice(0, at).reduce((sum, one) => sum + one, 0) / total;
  const size = shares[at] / total;
  const x = useSharedValue(start);
  const w = useSharedValue(size);
  useEffect(() => {
    const move = (to: number) => (still ? to : withTiming(to, { duration: 260, easing: IN_OUT }));
    x.value = move(start);
    w.value = move(size);
  }, [start, size, still, x, w]);
  const thumb = useAnimatedStyle(() => ({ width: w.value * width, transform: [{ translateX: x.value * width }] }));
  const fill = value === 'leave' ? misturar(theme.tokens.bg.elevated, theme.tokens.text.primary, 0.14) : value === 'delete' ? misturar(theme.tokens.status.warning, '#000000', 0.45) : theme.tokens.accent.base;
  const press = (choice: DecisionChoice) => { if (choice !== value) haptic.selection(); onPick(choice); };
  return <View accessibilityRole="radiogroup" accessibilityLabel={label} style={[styles.segments, stacked && styles.stacked, { backgroundColor: c.inset }]}>
    {stacked ? null : <View pointerEvents="none" style={styles.track} onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
      {width ? <Animated.View style={[styles.thumb, { backgroundColor: fill }, thumb]} /> : null}
    </View>}
    {options.map(({ choice, text }, index) => {
      const on = choice === value;
      return <Pressable key={choice} accessibilityRole="radio" accessibilityLabel={text} accessibilityState={{ checked: on }} onPress={() => press(choice)}
        style={[styles.segment, stacked ? [styles.row, on && { backgroundColor: fill }] : { flex: shares[index] }]}>
        <Text numberOfLines={2} style={[styles.segmentText, { color: !on ? c.muted : choice === 'leave' ? c.text : choice === 'delete' ? theme.ink.onAccent : theme.ink.onAction }]}>{text}</Text>
      </Pressable>;
    })}
  </View>;
}

// ---- O que vai acontecer ----

function LineCard({ line, state, done = 0, failures = [] }: { line: DecisionLine; state: 'waiting' | LineProgress['state']; done?: number; failures?: readonly string[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const { status } = theme.tokens;
  const total = line.items.length;
  const over = state === 'done';
  const title = decisionLineTitle(line, over);
  const color = line.effect === 'remove' ? status.warning : line.effect === 'stay' ? c.muted : c.accentText;
  const count = state === 'sending' && line.effect !== 'stay' && total > 1 ? m.main_machine_group_progress({ done, total }) : '';
  return <View style={[styles.line, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
    <View accessible accessibilityLabel={[title, decisionLineDetail(line), count].filter(Boolean).join('. ')} style={styles.lineRow}>
      <View style={[styles.lineIcon, { backgroundColor: line.effect === 'remove' ? withAlpha(status.warning, 0.16) : line.effect === 'stay' ? c.hover : c.accentDim }]}>
        <Icon name={EFFECT_ICON[line.effect]} size={23} color={color} />
      </View>
      <Animated.View key={title} entering={still ? undefined : FadeIn.duration(180)} style={styles.texts}>
        <Text style={[styles.lineTitle, { color: c.text }]}>{title}</Text>
        <Text style={[styles.lineDetail, { color: c.muted }]}>{decisionLineDetail(line)}</Text>
      </Animated.View>
      {count ? <Text style={[styles.count, { color: c.muted }]}>{count}</Text> : null}
      {over ? <Icon name="Check" size={22} color={status.success} /> : state === 'failed' ? <Icon name="TriangleAlert" size={20} color={status.warning} /> : null}
    </View>
    {failures.map((text) => <Notice key={text} error text={text} />)}
    {state === 'sending' && line.effect !== 'stay' ? <Bar part={done / total} color={line.effect === 'remove' ? status.warning : theme.tokens.accent.base} /> : null}
  </View>;
}

/** `landing`: o ícone ainda não chegou, então a linha também não diz que chegou. */
export function ProgressCard({ progress, landing = false }: { progress: LineProgress; landing?: boolean }) {
  const { line, state, done, failures } = progress;
  return <LineCard line={line} state={landing && state === 'done' && line.effect !== 'stay' ? 'sending' : state} done={done} failures={failures} />;
}

function Bar({ part, color }: { part: number; color: string }) {
  const still = useReducedMotion();
  // Um fio desde o começo: sem ele, a linha de um item só parece parada até terminar.
  const to = Math.max(0.06, part);
  const value = useSharedValue(still ? to : 0);
  useEffect(() => { value.value = still ? to : withTiming(to, { duration: 400, easing: OUT }); }, [still, to, value]);
  const anim = useAnimatedStyle(() => ({ width: `${value.value * 100}%` as const }));
  return <Animated.View pointerEvents="none" style={[styles.bar, { backgroundColor: color }, anim]} />;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  column: { flex: 1, alignSelf: 'center' },
  glow: { position: 'absolute', top: -110, left: 0, right: 0, height: 430 },
  text: { minHeight: 88, paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[3] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.44, textAlign: 'center' },
  body: { marginTop: theme.base.space[1], fontSize: theme.base.text.sm, lineHeight: 20, textAlign: 'center' },
  scroll: { flexGrow: 1, paddingBottom: theme.base.space[8] },
  list: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[4] },
  fade: { position: 'absolute', left: 0, right: 0, bottom: 0, height: 34 },
  foot: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  actions: { flexDirection: 'row' },
  second: { minHeight: 48, marginTop: theme.base.space[2] },
  textButton: { flex: 1, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  textButtonText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  card: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  header: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  icon: { width: 34, height: 34, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0 },
  strong: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  hint: { marginTop: theme.base.space[2], marginBottom: theme.base.space[1], paddingHorizontal: theme.base.space[0.5] },
  segments: { flexDirection: 'row', minHeight: 44, marginTop: theme.base.space[2], padding: theme.base.space[0.5], borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  stacked: { flexDirection: 'column', gap: theme.base.space[0.5] },
  track: { position: 'absolute', top: theme.base.space[0.5], bottom: theme.base.space[0.5], left: theme.base.space[0.5], right: theme.base.space[0.5] },
  thumb: { position: 'absolute', top: 0, bottom: 0, left: 0, borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  segment: { minHeight: 44, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  row: { alignItems: 'flex-start', paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  segmentText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, textAlign: 'center' },
  item: { borderTopWidth: 1, paddingHorizontal: theme.base.space[1] },
  itemRow: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[1] },
  itemName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  itemChoices: { paddingBottom: theme.base.space[2] },
  chipTouch: { minHeight: 44, minWidth: 124, maxWidth: '48%', justifyContent: 'center' },
  chip: { minHeight: 28, flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5],
    borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  chipText: { flexShrink: 1, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  line: { minHeight: 96, justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[4], borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  lineRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[4] },
  lineIcon: { width: 46, height: 46, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  lineTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  lineDetail: { fontSize: theme.base.text.xs, lineHeight: 19 },
  count: { alignSelf: 'flex-start', fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  bar: { position: 'absolute', left: 0, bottom: 0, height: 3 },
}));
