import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, ActivityIndicator, Pressable, Switch, Text, View } from 'react-native';
import Animated, { FadeIn, FadeInDown, useReducedMotion, useSharedValue } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { useIsFocused } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  differenceGroup, joinList, machineSendView, sendable, sendChosen, sendConfirmText, sendHeadline, sendLoginText, sendPhase, sendPicked,
  type MachineSendView, type SendEntry, type SendPhase, type SendRow, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Sheet } from '../../ui/Sheet';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { GROUP_ICON, useAbouts } from './Decide';
import { GhostButton, MainButton } from './Buttons';
import { Glow, useMachineIcons } from './MainMachineGate';
import { DECIDE_HEIGHT, DecideStage, OUT, Reveal, useClock, type DecideCargo, type DecideStop } from './Stage';
import { loadSend, pickEntries, reviewKept, sendNow, switchLogin, useSendSlot, type SendOrder, type SendSlot } from './sendStore';
import { openDecision, useMainMachine } from './store';

const ICON: Partial<Record<SendRow['item'], IconName>> = { claude_plugins: 'Plug', claude_accounts: 'User', hangar_appearance: 'Palette' };
const iconOf = (item: SendRow['item']): IconName => ICON[item] ?? GROUP_ICON[differenceGroup(item)];

interface Sending { view: MachineSendView; phase: SendPhase; slot: SendSlot }

/** O envio para esta máquina; `null` na principal, na que fica separada e enquanto ninguém escolheu a principal. */
export function useMachineSend(server: Server): Sending | null {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const remembered = useMainMachine((s) => s.remembered);
  const slot = useSendSlot(server.id);
  const view = useMemo(() => machineSendView(servers, reads, remembered, server.id, slot), [servers, reads, remembered, server.id, slot]);
  const main = view?.mainServer;
  const shown = !!view && view.state !== 'main' && view.state !== 'apart';
  // Desligada ou antiga, comparar só daria a falha que a tela já mostra.
  const ready = shown && view.state !== 'blocked';
  // A conexão que cai e volta compara de novo, sem desmarcar o que a pessoa escolheu.
  const opened = useRef('');
  useEffect(() => {
    if (!ready) return;
    void loadSend(server.id, opened.current !== server.id);
    opened.current = server.id;
  }, [ready, main, server.id]);
  if (!view || !shown) return null;
  const phase = sendPhase(view, slot.bringing);
  return { view, slot, phase: slot.busy && phase !== 'login' ? 'sending' : phase };
}

/** O palco, o que falta por tipo e o login do Git. */
export function MachineSend({ server, sending: { view, phase, slot } }: { server: Server; sending: Sending }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const away = useContext(WorkingMarkPaused);
  const live = useIsFocused() && !away;
  const clock = useClock(!still && live);
  const shrink = useSharedValue(1);
  const [width, setWidth] = useState(0);
  const icons = useMachineIcons(useMemo(() => [view.mainServer, server.id], [view.mainServer, server.id]));
  const { title, body } = sendHeadline(view, phase);
  const said = `${title}. ${body}`;
  useEffect(() => { AccessibilityInfo.announceForAccessibility(said); }, [said]);
  const was = useRef(phase);
  useEffect(() => {
    if (was.current === 'sending' && phase === 'done') haptic.success();
    if (was.current !== 'failed' && was.current !== 'comparing' && phase === 'failed') haptic.error();
    was.current = phase;
  }, [phase]);
  if (view.state === 'blocked') return <Notice error text={view.reason} />;

  const cargo: DecideCargo[] = phase === 'login' ? [{ icon: 'GitBranch', from: null }] : view.rows.filter(({ state }) => state === 'sending').map(({ item }) => ({ icon: iconOf(item), from: null }));
  const stop = (id: string, name: string, badge: DecideStop['badge']): DecideStop => ({ id, name, icon: icons[id] ?? 'Monitor', badge });
  const locked = phase === 'sending' || phase === 'login';
  return <>
    <View onLayout={(event) => setWidth(event.nativeEvent.layout.width)} style={styles.top}>
      <View pointerEvents="none" style={styles.glow}><Glow clock={clock} color={theme.tokens.accent.base} steady /></View>
      <View style={styles.stage}>
        {width ? <DecideStage outward main={stop(view.mainServer, view.main, null)} others={[stop(server.id, view.machine, phase === 'done' ? 'ok' : phase === 'failed' ? 'warn' : null)]}
          cargo={cargo} moving={locked && live} width={width} shrink={shrink} /> : null}
      </View>
      <Animated.View key={title} entering={still ? undefined : FadeInDown.duration(350).easing(OUT).withInitialValues({ transform: [{ translateY: 8 }] })} style={styles.heading}>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
        {body ? <Text style={[styles.body, { color: c.muted }]}>{body}</Text> : null}
      </Animated.View>
    </View>
    {phase === 'comparing' ? <Skeleton /> : view.rows.length ? <MachineGroup>
      {view.rows.map((row) => <TypeRow key={row.item} server={server} row={row} picks={slot.picks} locked={locked} />)}
    </MachineGroup> : null}
    {phase !== 'comparing' && view.equal.length ? <Equal names={view.equal} /> : null}
    {phase === 'comparing' ? null : <Login id={server.id} view={view} slot={slot} locked={locked} />}
    <Notice error text={slot.extrasError} />
    {!locked && (view.asks || view.kept) ? <MachineGroup>
      {view.asks ? <MachineRow title={!view.decide ? m.main_machine_send_decide_other() : view.decide === 1 ? m.main_machine_send_decide_row_one() : m.main_machine_send_decide_row_many({ count: view.decide })}
        onPress={() => { haptic.selection(); openDecision(); }} /> : null}
      {view.kept ? <MachineRow title={view.kept === 1 ? m.main_machine_send_kept_row_one() : m.main_machine_send_kept_row_many({ count: view.kept })}
        onPress={() => { haptic.selection(); void reviewKept(server); }} /> : null}
    </MachineGroup> : null}
    <Notice error text={slot.keptError} />
  </>;
}

interface Asked extends SendOrder { title: string; body: string; confirm: string; main: string }

/** O botão parado embaixo e a confirmação dele. */
export function SendBar({ server, sending: { view, phase, slot }, onDone }: { server: Server; sending: Sending; onDone: () => void }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const [asked, setAsked] = useState<Asked | null>(null);
  // O texto fica enquanto a folha desce.
  const [open, setOpen] = useState(false);
  if (view.state === 'blocked') return null;
  const needsLogin = phase === 'failed' && view.sites.length > 0;
  const marked = sendChosen(view, slot.picks);
  const chosen = needsLogin ? marked.filter(({ state }) => state === 'failed') : marked;
  const sites = needsLogin ? view.sites : slot.login ? slot.offered : [];
  const loginOnly = sites.length > 0 && (needsLogin || !chosen.length);
  const ask = () => {
    haptic.selection();
    setAsked({ chosen, sites, main: view.mainServer, reads: useMainMachine.getState().reads, ...(loginOnly
      ? { title: m.main_machine_send_login_title(), body: chosen.length ? sendConfirmText(view, chosen, sites) : sendLoginText(view.machine, sites), confirm: m.main_machine_send_login_confirm() }
      : { title: m.main_machine_send_confirm_title({ machine: view.machine }), body: sendConfirmText(view, chosen, sites), confirm: m.main_machine_send_confirm() }) });
    setOpen(true);
  };
  // Trocada a principal, o que foi escolhido era da outra: a folha fecha.
  const asking = open && asked?.main === view.mainServer;
  const confirm = () => { if (!asked || !asking) return; haptic.selection(); setOpen(false); void sendNow(server.id, asked); };
  const button = phase === 'comparing' ? <MainButton label={m.main_machine_send_comparing()} look="off" />
    : phase === 'sending' || phase === 'login' ? <MainButton label={m.main_machine_send_sending()} look="busy" />
      : phase === 'done' && !loginOnly ? <MainButton label={m.main_machine_send_done()} look="plain" onPress={() => { haptic.selection(); onDone(); }} />
        : <MainButton look={chosen.length || loginOnly ? 'accent' : 'off'} onPress={chosen.length || loginOnly ? ask : undefined}
          label={needsLogin && chosen.length ? m.main_machine_send_button_login() : loginOnly ? m.main_machine_send_login_confirm()
            : chosen.length && chosen.every(({ state }) => state === 'failed') ? m.main_machine_send_button_retry() : m.main_machine_send_button({ machine: view.machine })} />;
  return <View style={styles.foot}>
    <LinearGradient pointerEvents="none" colors={[withAlpha(theme.tokens.bg.base, 0), theme.tokens.bg.base]} style={styles.fade} />
    <View style={styles.actions}>{button}</View>
    <Sheet open={asking} sizes={['auto']} onDismiss={() => setOpen(false)}>
      {asked ? <View style={styles.sheet}>
        <Text accessibilityRole="header" style={[styles.sheetTitle, { color: c.text }]}>{asked.title}</Text>
        <Text style={[styles.sheetBody, { color: c.muted }]}>{asked.body}</Text>
        <View style={[styles.actions, styles.sheetActions]}>
          <GhostButton label={m.main_machine_send_not_now()} onPress={() => setOpen(false)} />
          <MainButton label={asked.confirm} look="accent" onPress={confirm} />
        </View>
      </View> : null}
    </Sheet>
  </View>;
}

function TypeRow({ server, row, picks, locked }: { server: Server; row: SendRow; picks: SendSlot['picks']; locked: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const still = useReducedMotion();
  const { id } = server;
  const [open, setOpen] = useState(false);
  const abouts = useAbouts(server, open ? row.entries.map(({ about }) => about) : []);
  const { success, warning } = theme.tokens.status;
  const free = row.entries.filter(sendable);
  const on = free.filter((entry) => sendPicked(entry, picks)).length;
  const checked = !on ? false : on === free.length ? true : 'mixed' as const;
  return <View style={[styles.type, { borderTopColor: c.border }, row.state === 'failed' && { backgroundColor: withAlpha(warning, 0.1) }]}>
    <View style={styles.row}>
      <Pressable accessibilityRole="button" accessibilityLabel={row.name} accessibilityValue={{ text: row.text }} accessibilityState={{ expanded: open }} onPress={() => { haptic.selection(); setOpen((now) => !now); }} style={styles.rowTouch}>
        <View style={[styles.square, { backgroundColor: c.accentDim }]}><Icon name={iconOf(row.item)} size={19} color={c.accentText} /></View>
        <View style={styles.texts}>
          <Text style={[styles.name, { color: c.text }]}>{row.name}</Text>
          <Animated.View key={row.text} entering={still ? undefined : FadeIn.duration(180)} style={styles.under}>
            <Text style={[styles.small, { flexShrink: 1, color: row.state === 'done' ? success : row.state === 'failed' ? warning : c.muted }]}>{row.text}</Text>
            <DisclosureChevron open={open} color={c.faint} />
          </Animated.View>
        </View>
      </Pressable>
      {row.state === 'idle' ? <Check label={row.name} checked={checked} disabled={locked} onPress={() => pickEntries(id, free.map(({ entry }) => entry), checked !== true)} />
        : <View style={styles.mark}><StateMark state={row.state} /></View>}
    </View>
    {open ? <Animated.View entering={still ? undefined : FadeIn.duration(180)} style={styles.entries}>
      {abouts.error ? <Text style={[styles.small, { color: c.muted }]}>{m.shared_config_translate_failed({ error: abouts.error })}</Text> : null}
      {row.entries.map((entry) => <EntryRow key={entry.entry} entry={entry} about={abouts.of(entry.about)} picked={sendPicked(entry, picks)} locked={locked} onPick={(picked) => pickEntries(id, [entry.entry], picked)} />)}
    </Animated.View> : null}
  </View>;
}

function EntryRow({ entry, about, picked, locked, onPick }: { entry: SendEntry; about: string; picked: boolean; locked: boolean; onPick: (picked: boolean) => void }) {
  const c = useSettingsColors();
  const free = sendable(entry);
  return <View style={[styles.entry, { borderTopColor: c.border }]}>
    <View style={styles.texts}>
      <Text style={[styles.entryName, { color: c.text }]}>{entry.name}</Text>
      {about ? <Text style={[styles.small, { color: c.muted }]}>{about}</Text> : null}
      <Notice error text={[entry.reason, entry.detail].filter(Boolean).join('\n')} />
    </View>
    {free ? <Check label={entry.name} checked={picked} disabled={locked} onPress={() => onPick(!picked)} /> : <View style={styles.mark}><StateMark state={entry.state} /></View>}
  </View>;
}

function StateMark({ state }: { state: SendRow['state'] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return state === 'sending' ? <ActivityIndicator size="small" color={c.accentText} />
    : <Icon name={state === 'done' ? 'Check' : 'CircleAlert'} size={22} color={state === 'done' ? theme.tokens.status.success : theme.tokens.status.warning} />;
}

function Check({ label, checked, disabled, onPress }: { label: string; checked: boolean | 'mixed'; disabled: boolean; onPress: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  return <Pressable accessibilityRole="checkbox" accessibilityLabel={label} accessibilityState={{ checked, disabled }} disabled={disabled}
    onPress={() => { haptic.selection(); onPress(); }} style={[styles.mark, disabled && styles.off]}>
    <View style={[styles.box, { borderColor: c.faint }]}>
      <Reveal on={checked !== false} from={0.7} style={[styles.boxOn, { backgroundColor: c.accent }]}><Icon name={checked === 'mixed' ? 'Minus' : 'Check'} size={15} color={theme.ink.onAction} /></Reveal>
    </View>
  </Pressable>;
}

/** Os tipos que não têm nada a enviar. */
function Equal({ names }: { names: readonly string[] }) {
  const c = useSettingsColors();
  const [open, setOpen] = useState(false);
  const text = names.length === 1 ? m.main_machine_send_equal_one() : m.main_machine_send_equal_many({ count: names.length });
  return <Pressable accessibilityRole="button" accessibilityLabel={text} accessibilityHint={m.main_machine_send_see()} accessibilityState={{ expanded: open }} onPress={() => { haptic.selection(); setOpen((now) => !now); }} style={styles.equal}>
    <View style={styles.equalRow}>
      <Icon name="Check" size={16} color={c.muted} />
      <Text style={[styles.equalText, { color: c.muted }]}>{text}</Text>
      <Text style={[styles.equalSee, { color: c.text }]}>{m.main_machine_send_see()}</Text>
      <DisclosureChevron open={open} size={15} color={c.text} />
    </View>
    {open ? <Text style={[styles.small, { color: c.muted }]}>{joinList([...names])}</Text> : null}
  </Pressable>;
}

/** O login do Git só vai se a pessoa pedir. */
function Login({ id, view, slot, locked }: { id: string; view: MachineSendView; slot: SendSlot; locked: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const gone = slot.brought.length > 0 && !view.sites.length && !slot.loginError;
  if (!gone && !slot.offered.length && !view.sites.length && !slot.loginError) return null;
  const text = gone ? m.main_machine_send_login_sent({ machine: view.machine }) : slot.login ? m.main_machine_send_login_on() : m.main_machine_send_login_off();
  return <View>
    <MachineGroup>
      <View style={[styles.row, styles.login]}>
        <View style={[styles.square, { backgroundColor: theme.tokens.fillSubtle }]}><Icon name="GitBranch" size={19} color={c.text} /></View>
        <View style={styles.texts}>
          <Text style={[styles.name, { color: c.text }]}>{m.main_machine_send_login_row()}</Text>
          <Text style={[styles.small, { color: gone ? theme.tokens.status.success : c.muted }]}>{text}</Text>
        </View>
        {gone ? <View style={styles.mark}><StateMark state="done" /></View> : slot.bringing ? <View style={styles.mark}><StateMark state="sending" /></View>
          : <Switch accessibilityLabel={m.main_machine_send_login_row()} accessibilityHint={text} value={slot.login} disabled={locked || !slot.offered.length} trackColor={{ true: c.accent }}
            onValueChange={(on) => { haptic.selection(); switchLogin(id, on); }} />}
      </View>
      {slot.loginError ? <View style={styles.loginError}><Notice error text={slot.loginError} /></View> : null}
    </MachineGroup>
    {view.sites.length && !locked ? <View pointerEvents="none" style={[StyleSheet.absoluteFill, styles.ring, { borderColor: c.accent }]} /> : null}
  </View>;
}

function Skeleton() {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const fill = { backgroundColor: theme.tokens.fillSubtle };
  return <View accessibilityElementsHidden importantForAccessibility="no-hide-descendants"><MachineGroup>
    {[92, 78, 118].map((width) => <View key={width} style={[styles.row, styles.type, { borderTopColor: c.border }]}>
      <View style={[styles.square, fill]} />
      <View style={[styles.texts, styles.bars]}><View style={[styles.bar, fill, { width }]} /><View style={[styles.bar, fill, { width: width * 0.65 }]} /></View>
    </View>)}
  </MachineGroup></View>;
}

const styles = StyleSheet.create((theme) => ({
  top: { marginBottom: -theme.base.space[1] },
  glow: { position: 'absolute', top: -130, left: -theme.base.space[3], right: -theme.base.space[3], height: 430 },
  stage: { height: DECIDE_HEIGHT },
  heading: { minHeight: 62, paddingHorizontal: theme.base.space[2] },
  title: { fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold, letterSpacing: -0.44, textAlign: 'center' },
  body: { marginTop: theme.base.space[1], fontSize: theme.base.text.sm, lineHeight: 20, textAlign: 'center' },
  type: { borderTopWidth: 1 },
  row: { minHeight: 60, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingRight: theme.base.space[2] },
  rowTouch: { flex: 1, minHeight: 60, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[4], paddingVertical: theme.base.space[2] },
  square: { width: 36, height: 36, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  under: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 18 },
  mark: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  off: { opacity: 0.45 },
  box: { width: 24, height: 24, borderWidth: 2, borderRadius: theme.base.radius.sm, borderCurve: 'continuous' },
  boxOn: { position: 'absolute', top: -2, left: -2, width: 24, height: 24, borderRadius: theme.base.radius.sm, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  entries: { paddingLeft: theme.base.space[4], paddingRight: theme.base.space[2] },
  entry: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[1], borderTopWidth: 1 },
  entryName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  equal: { minHeight: 44, justifyContent: 'center', gap: theme.base.space[1], paddingHorizontal: theme.base.space[4] },
  equalRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  equalText: { flex: 1, fontSize: theme.base.text.sm },
  equalSee: { fontSize: theme.base.text.sm },
  login: { minHeight: 66, paddingLeft: theme.base.space[4], paddingRight: theme.base.space[3] },
  loginError: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[3] },
  ring: { borderWidth: 1.5, borderRadius: theme.base.radius.md },
  bars: { gap: theme.base.space[2] },
  bar: { height: 11, borderRadius: theme.base.radius.sm },
  foot: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[2] },
  fade: { position: 'absolute', left: 0, right: 0, top: -34, height: 34 },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  sheet: { paddingHorizontal: theme.base.space[5], paddingTop: theme.base.space[4], paddingBottom: theme.base.space[6] },
  sheetTitle: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  sheetBody: { marginTop: theme.base.space[2], fontSize: theme.base.text.sm, lineHeight: 21 },
  sheetActions: { marginTop: theme.base.space[5] },
}));
