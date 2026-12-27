import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, Pressable, Text, View } from 'react-native';
import { useReducedMotion, type SharedValue } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  configSyncItemLabel, isSimpleDifference, joinList, mainMachineConflicts, mainMachineDifferencesText, mainMachineFailures, mainMachineGate, mainMachineManualText, mainMachineProgress,
  type ConfigSyncItem, type MachineProgress, type MainMachineProgress, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { useServers } from '../../stores/servers';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineRow, type MachineView } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { GhostButton, MainButton, useMachineIcons } from './MainMachineGate';
import { LEG_MS, MiniStage, type MiniStop } from './Stage';
import {
  differenceCards, ignoreDifferences, saveChoice, seenConflicts, sendDifferences, useMainMachine, type CardState, type DifferenceCard,
} from './store';

const ITEM_ICON: Record<string, IconName> = {
  claude_instructions: 'FileText', claude_skills: 'Blocks', claude_agents: 'Bot', claude_hooks: 'Webhook', claude_plugins: 'Puzzle', claude_mcp: 'Plug',
  claude_env: 'Variable', claude_settings: 'Settings', codex: 'Terminal', engines: 'Cpu', api_keys: 'Key', hangar_prefs: 'SlidersHorizontal', hangar_settings: 'SlidersHorizontal',
};
const itemIcon = (item: string): IconName => ITEM_ICON[item] ?? 'Settings';

/** O andamento de todas e as diferenças, do jeito que as telas de Máquinas mostram. */
export function useMainMachineOverview(): { servers: Server[]; progress: MainMachineProgress; cards: DifferenceCard[] } {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const failed = useMainMachine((s) => s.failed);
  const taps = useMainMachine((s) => s.taps);
  const remembered = useMainMachine((s) => s.remembered);
  const progress = useMemo(() => mainMachineProgress(servers, reads, remembered, failed), [servers, reads, remembered, failed]);
  const cards = useMemo(() => differenceCards(servers, reads, taps), [servers, reads, taps]);
  return { servers, progress, cards };
}

// ---- A linha da máquina ----

export function machineStateText(machine: MachineProgress): string {
  switch (machine.state) {
    case 'apart': return m.main_machine_apart();
    case 'unlinked': return m.main_machine_unlinked();
    case 'sending': return m.main_machine_syncing();
    case 'waiting': return machine.reason || m.main_machine_waiting();
    default: return machine.reason || m.main_machine_up_to_date();
  }
}

type PillTone = 'accent' | 'warning' | 'success';

/** Máquina com a principal escolhida: o ponto diz se responde, a linha diz como estão os ajustes, a pílula o que falta. */
export const MachineStateRow = memo(function MachineStateRow({ id, name, icon, dot, dotLabel, text, pill, tone, onOpen }: {
  id: string; name: string; icon: IconName; dot: 'success' | 'error' | 'idle'; dotLabel?: string; text: string; pill?: string; tone: PillTone; onOpen: (id: string) => void;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { status, bg } = theme.tokens;
  const color = tone === 'accent' ? c.accentText : status[tone];
  return <MachineRow title={name} description={text} metaLabel={[dotLabel, pill].filter(Boolean).join(', ')} tint={tone === 'warning' && !!pill} onPress={() => onOpen(id)}
    leading={<View style={[styles.machine, { backgroundColor: c.inset }]}>
      <Icon name={icon} size={19} color={c.muted} />
      <View style={[styles.dot, { borderColor: bg.surface, backgroundColor: dot === 'idle' ? c.faint : status[dot] }]} />
    </View>}
    trailing={pill ? <Text style={[styles.pill, { color, backgroundColor: tone === 'accent' ? c.accentDim : withAlpha(color, 0.16) }]}>{pill}</Text> : null} />;
});

/** A pílula de uma máquina: a principal, o que ela tem de diferente, ou que acabou de ficar igual. */
export function machinePill(machine: MachineProgress, cards: readonly DifferenceCard[]): { pill?: string; tone: PillTone } {
  if (machine.role === 'main') return { pill: m.main_machine_badge(), tone: 'accent' };
  if (machine.state === 'unlinked') return { pill: m.main_machine_unlinked(), tone: 'warning' };
  if (machine.differences) return { pill: mainMachineDifferencesText(machine.differences), tone: 'warning' };
  const sent = cards.some((card) => card.state === 'done' && card.difference.machines.some((one) => one.server === machine.server));
  return { pill: sent ? mainMachineDifferencesText(0) : undefined, tone: 'success' };
}

// ---- Diferenças ----

/** O envio fica na tela até o ícone passar por todo o caminho. */
function useShown(state: CardState, legs: number): CardState {
  const still = useReducedMotion();
  const [shown, setShown] = useState(state);
  const since = useRef(0);
  useEffect(() => {
    if (state === shown) return;
    if (state === 'sending') { since.current = Date.now(); setShown(state); return; }
    const land = () => {
      setShown(state);
      if (shown === 'sending') { if (state === 'done') haptic.success(); else if (state === 'failed') haptic.error(); }
    };
    const left = shown === 'sending' && !still ? since.current + 150 + legs * LEG_MS - Date.now() : 0;
    if (left <= 0) { land(); return; }
    const timer = setTimeout(land, left);
    return () => clearTimeout(timer);
  }, [state, shown, legs, still]);
  return shown;
}

/** De onde o item sai, a principal e quem recebe. */
export function miniStops(card: DifferenceCard, progress: MainMachineProgress, icons: Record<string, IconName>): MiniStop[] {
  const on = progress.machines.filter((machine) => machine.role !== 'apart');
  const main = on.find((machine) => machine.role === 'main');
  const option = card.option ?? card.difference.options.find((one) => one.keep !== 'delete');
  const source = option?.keep === 'here' ? on.find((machine) => machine.server === option.server) : main;
  const rest = on.filter((machine) => machine !== main && machine !== source);
  const stop = (machine: MachineProgress): MiniStop => ({ id: machine.server, name: machine.name, icon: icons[machine.server] ?? 'Monitor', main: machine === main });
  return [
    ...(source && source !== main ? [stop(source)] : []), ...(main ? [stop(main)] : []),
    ...(rest.length === 1 ? [stop(rest[0])] : rest.length ? [{ id: 'rest', name: joinList(rest.map((machine) => machine.name)), icon: 'Layers' as const, main: false }] : []),
  ];
}

const explain = ({ difference }: DifferenceCard): string => (difference.kind === 'new' ? mainMachineManualText(difference.item) : difference.detail);

function Failures({ card }: { card: DifferenceCard }) {
  return <>{card.lost ? <Notice error text={m.main_machine_send_lost({ name: card.difference.name })} /> : null}{card.failures.map((one) => <View key={one.server}>
    <Notice error text={card.leave ? `${one.name}: ${one.reason}` : m.main_machine_not_received({ machine: one.name, reason: one.reason })} />
    {one.detail ? <Notice text={one.detail} /> : null}
  </View>)}</>;
}

const deleting = (card: DifferenceCard): boolean => card.option?.keep === 'delete';

/** O item, com o que está acontecendo com ele. */
function ItemLine({ card, state }: { card: DifferenceCard; state: CardState }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { difference } = card;
  const done = state === 'done';
  const text = state === 'sending' ? deleting(card) ? m.main_machine_deleting() : m.main_machine_sending() : done ? deleting(card) ? m.main_machine_deleted_all() : m.main_machine_sent_all()
    : difference.kind === 'new' ? difference.detail : joinList(difference.machines.map((one) => one.name));
  return <>
    <View style={[styles.itemIcon, { backgroundColor: c.accentDim }]}><Icon name={itemIcon(difference.item)} size={20} color={c.accentText} /></View>
    <View style={styles.texts}>
      <Text style={[styles.strong, { color: c.text }]}>{difference.name}</Text>
      <Text style={[styles.small, { color: done ? theme.tokens.status.success : c.muted }]}>{text}</Text>
    </View>
  </>;
}

/** "Apagar em todas": mais leve que os outros botões, e só depois de confirmar. */
function DeleteLink({ card, state }: { card: DifferenceCard; state: CardState }) {
  const c = useSettingsColors();
  const { difference } = card;
  const option = difference.options.find((one) => one.keep === 'delete');
  if (!option || state === 'sending' || state === 'done') return null;
  const disabled = state === 'leaving';
  // O programa de um plugin não tem cópia: para voltar, instala-se de novo.
  const effect = difference.entry.startsWith('claude_plugins/') ? m.main_machine_delete_confirm_plugin() : m.main_machine_delete_confirm_body();
  const confirm = () => Alert.alert(m.main_machine_delete_confirm_title({ name: difference.name }), effect, [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: option.text, style: 'destructive', onPress: () => { haptic.selection(); void sendDifferences([{ difference, option }]); } },
  ]);
  return <Pressable accessibilityRole="button" accessibilityLabel={`${option.text}, ${difference.name}`} accessibilityState={{ disabled }} disabled={disabled} onPress={confirm}
    style={[styles.delete, disabled && styles.off]}>
    <Text style={[styles.small, { color: c.muted }]}>{option.text}</Text>
  </Pressable>;
}

/** Os botões de uma diferença. Com mais de uma versão, ou apagada, a pessoa escolhe qual vale. */
function Choices({ card, state }: { card: DifferenceCard; state: CardState }) {
  const { difference } = card;
  const { options } = difference;
  const single = isSimpleDifference(difference) ? options[0] : null;
  const send = (option: (typeof options)[number]) => { haptic.selection(); void sendDifferences([{ difference, option }]); };
  // "Tentar de novo" repete o que falhou: o envio, ou o "Deixar assim". Se pode ter sido o "Apagar em todas", este botão mandaria o item às outras.
  const erasing = card.option ? card.option.keep === 'delete' : options.some((option) => option.keep === 'delete');
  const again = state === 'failed' && (card.leave || !erasing) ? m.main_machine_retry() : null;
  const leave = <GhostButton label={(card.leave && again) || m.main_machine_leave()} disabled={state !== 'idle' && state !== 'failed'} onPress={() => { haptic.selection(); void ignoreDifferences([difference]); }} />;
  if (state === 'sending' || state === 'done') return <View style={styles.actions}>{leave}
    <MainButton compact label={state === 'done' ? deleting(card) ? m.main_machine_deleted() : m.main_machine_synced() : deleting(card) ? m.main_machine_deleting() : m.main_machine_sending()} look={state === 'done' ? 'done' : 'busy'} />
  </View>;
  if (single) return <View style={styles.stack}>
    <View style={styles.actions}>{leave}
      <MainButton compact label={(!card.leave && again) || single.text} look={state === 'leaving' ? 'off' : 'accent'} onPress={state === 'leaving' ? undefined : () => send(single)} />
    </View>
    <DeleteLink card={card} state={state} />
  </View>;
  return <View style={styles.stack}>
    {options.filter((option) => option.keep !== 'delete').map((option) => <View key={`${option.keep}:${option.server}`} style={styles.actions}>
      <GhostButton label={option.text} disabled={state === 'leaving'} onPress={() => send(option)} />
    </View>)}
    <View style={styles.actions}>{leave}</View>
    <DeleteLink card={card} state={state} />
  </View>;
}

/** Uma diferença só: o cartão do mock, com o palco pequeno. */
function DifferencePanel({ card, progress, icons, clock }: { card: DifferenceCard; progress: MainMachineProgress; icons: Record<string, IconName>; clock: SharedValue<number> }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(0);
  const stops = miniStops(card, progress, icons);
  // Apagar não leva nada a lugar nenhum: o palco fica parado.
  const still = deleting(card);
  const state = useShown(card.state, still ? 0 : stops.length - 1);
  return <View style={[styles.panel, { backgroundColor: c.inset, borderColor: c.border }]}>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{card.difference.title}</Text>
    <Text style={[styles.note, { color: c.muted }]}>{explain(card)}</Text>
    <View style={styles.mini} onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
      {width ? <MiniStage stops={stops} icon={itemIcon(card.difference.item)} state={!still && (state === 'sending' || state === 'done') ? state : 'idle'} width={width} clock={clock} /> : null}
    </View>
    <View style={[styles.item, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}><ItemLine card={card} state={state} /></View>
    {state === 'failed' ? <Failures card={card} /> : null}
    <Choices card={card} state={state} />
  </View>;
}

const selectable = (card: DifferenceCard) => card.difference.kind === 'new' && isSimpleDifference(card.difference) && (card.state === 'idle' || card.state === 'failed');

/** Várias: grupos por tipo, as simples marcadas e mandadas juntas, as que pedem escolha abertas uma a uma. */
function DifferenceList({ cards }: { cards: readonly DifferenceCard[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [picked, setPicked] = useState<readonly string[]>([]);
  const [open, setOpen] = useState<string | null>(null);
  const groups = [...new Set(cards.map((card) => card.difference.item))].map((item) => ({ item, cards: cards.filter((card) => card.difference.item === item) }));
  const chosen = cards.filter((card) => selectable(card) && picked.includes(card.difference.entry));
  const waiting = cards.filter((card) => card.state !== 'done').length;
  const toggle = (entries: readonly string[], on: boolean) => { haptic.selection(); setPicked((list) => on ? [...new Set([...list, ...entries])] : list.filter((entry) => !entries.includes(entry))); };
  const clear = () => { haptic.selection(); setPicked([]); };
  return <View style={[styles.panel, { backgroundColor: c.inset, borderColor: c.border }]}>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{mainMachineDifferencesText(waiting)}</Text>
    <Text style={[styles.note, { color: c.muted }]}>{m.main_machine_manual_other()}</Text>
    {groups.map(({ item, cards: list }) => {
      const free = list.filter(selectable).map((card) => card.difference.entry);
      const all = free.length > 0 && free.every((entry) => picked.includes(entry));
      return <View key={item} style={styles.stack}>
        <View style={styles.groupHead}>
          <Text accessibilityRole="header" style={[styles.group, { color: c.faint }]}>{configSyncItemLabel(item as ConfigSyncItem)}</Text>
          {free.length > 1 ? <Pressable accessibilityRole="checkbox" accessibilityLabel={`${m.main_machine_check_all()}, ${configSyncItemLabel(item as ConfigSyncItem)}`}
            accessibilityState={{ checked: all }} onPress={() => toggle(free, !all)} style={styles.checkAll}>
            <Text style={[styles.strong, { color: c.accentText }]}>{m.main_machine_check_all()}</Text>
          </Pressable> : null}
        </View>
        {list.map((card) => {
          const { entry, name } = card.difference;
          const free = selectable(card);
          const on = free && picked.includes(entry);
          const choose = !free && (card.state === 'idle' || card.state === 'failed');
          return <View key={entry} style={[styles.box, { backgroundColor: superficie(theme, 0.6), borderColor: on ? c.accent : c.border }]}>
            <Pressable accessibilityRole={free ? 'checkbox' : 'button'} accessibilityLabel={name} accessibilityState={free ? { checked: on } : { expanded: open === entry, disabled: !choose }}
              disabled={!free && !choose} onPress={() => free ? toggle([entry], !on) : setOpen((now) => now === entry ? null : entry)} style={styles.itemRow}>
              <ItemLine card={card} state={card.state} />
              {free ? <Icon name={on ? 'SquareCheck' : 'Square'} size={22} color={on ? c.accent : c.faint} />
                : choose ? <Icon name={open === entry ? 'ChevronUp' : 'ChevronDown'} size={18} color={c.faint} /> : null}
            </Pressable>
            {card.state === 'failed' ? <View style={styles.inside}><Failures card={card} /></View> : null}
            {free ? <DeleteLink card={card} state={card.state} /> : null}
            {choose && open === entry ? <View style={styles.inside}>
              <Text style={[styles.small, { color: c.muted }]}>{card.difference.kind === 'gone' ? `${card.difference.title}. ${card.difference.detail}` : card.difference.detail}</Text>
              <Choices card={card} state={card.state} />
            </View> : null}
          </View>;
        })}
      </View>;
    })}
    {cards.some(selectable) ? <View style={styles.actions}>
      <GhostButton label={m.main_machine_leave()} disabled={!chosen.length} onPress={() => { clear(); void ignoreDifferences(chosen.map((card) => card.difference)); }} />
      <MainButton compact label={m.main_machine_sync()} look={chosen.length ? 'accent' : 'off'} onPress={chosen.length
        ? () => { clear(); void sendDifferences(chosen.map((card) => ({ difference: card.difference, option: card.difference.options[0] }))); } : undefined} />
    </View> : null}
  </View>;
}

/** Mudou dos dois lados: valeu a principal, e a pessoa precisa saber onde ficou a outra versão. */
function Conflicts() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const failed = useMainMachine((s) => s.seenFailed);
  const conflicts = useMemo(() => mainMachineConflicts(servers, reads), [servers, reads]);
  const [busy, setBusy] = useState(false);
  if (!conflicts.length) return null;
  const warning = theme.tokens.status.warning;
  const acknowledge = async () => {
    haptic.selection();
    setBusy(true);
    try { await seenConflicts(conflicts); } finally { setBusy(false); }
  };
  return <View style={[styles.panel, { backgroundColor: withAlpha(warning, 0.08), borderColor: withAlpha(warning, 0.4) }]}>
    {conflicts.map((conflict) => <View key={`${conflict.server}:${conflict.entry}`} style={styles.conflict}>
      <Icon name="TriangleAlert" size={18} color={warning} />
      <View style={styles.texts}>
        <Text style={[styles.body, { color: c.text }]}>{conflict.text}</Text>
        {conflict.backup ? <Text selectable style={[styles.small, { color: c.muted }]}>{conflict.backup}</Text> : null}
      </View>
    </View>)}
    {failed.map((one) => <Notice key={one.server} error text={`${one.name}: ${one.reason}`} />)}
    <View style={styles.actions}><GhostButton label={m.main_machine_understood()} disabled={busy} onPress={() => { void acknowledge(); }} /></View>
  </View>;
}

/** O que a lista de Máquinas mostra embaixo dela. */
export function MachineDifferences({ progress, cards, clock }: { progress: MainMachineProgress; cards: readonly DifferenceCard[]; clock: SharedValue<number> }) {
  const ids = useMemo(() => progress.machines.map((machine) => machine.server), [progress]);
  const icons = useMachineIcons(ids);
  return <>
    <Conflicts />
    {cards.length === 1 ? <DifferencePanel key={cards[0].difference.entry} card={cards[0]} progress={progress} icons={icons} clock={clock} />
      : cards.length ? <DifferenceList cards={cards} /> : null}
  </>;
}

// ---- No detalhe da máquina ----

/** Tornar principal, separar ou voltar a receber, e o que não chegou nesta máquina. */
export function MachineSync({ server, onNavigate }: { server: Server; onNavigate: (view: MachineView) => void }) {
  const { servers, progress } = useMainMachineOverview();
  const reads = useMainMachine((s) => s.reads);
  const saving = useMainMachine((s) => s.saving);
  const saveFailed = useMainMachine((s) => s.saveFailed);
  const remembered = useMainMachine((s) => s.remembered);
  const gate = useMemo(() => mainMachineGate(servers, reads, remembered), [servers, reads, remembered]);
  const own = gate.machines.find((machine) => machine.server === server.id);
  if (!own || gate.machines.length < 2) return null;
  const machine = progress.machines.find((one) => one.server === server.id);
  const main = progress.machines.find((one) => one.role === 'main');
  const apart = progress.machines.filter((one) => one.role === 'apart' && one.server !== server.id).map((one) => one.server);
  const choose = (to: string, list: readonly string[]) => { haptic.selection(); void saveChoice(to, list, server.id); };
  const promote = () => Alert.alert(m.main_machine_make_main_confirm_title({ machine: server.label }), m.main_machine_make_main_confirm_body(), [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: m.main_machine_make_main(), onPress: () => choose(server.id, apart) },
  ]);
  const unsaved = saveFailed?.page === server.id ? saveFailed.list : [];
  const failures = mainMachineFailures(servers, reads).filter((one) => one.server === server.id);
  return <>
    <MachineGroup>
      {machine ? <MachineRow title={machine.role === 'main' ? m.main_machine_badge() : m.main_machine_sync_title()} description={machine.state === 'unlinked' ? machine.reason : machineStateText(machine)}
        onPress={machine.state === 'unlinked' ? () => onNavigate('peers') : undefined} /> : null}
      {machine?.role === 'main' ? null : <MachineRow title={m.main_machine_make_main()} action disabled={saving || !own.choosable}
        description={own.choosable ? m.main_machine_choose_body() : own.text} onPress={promote} />}
      {machine && machine.role !== 'main' && main ? <MachineRow title={m.main_machine_receive_toggle()} description={m.main_machine_receive_toggle_hint()} checked={machine.role === 'receives'}
        selected={machine.role === 'receives'} disabled={saving || !own.separable} onPress={() => choose(main.server, machine.role === 'apart' ? apart : [...apart, server.id])} /> : null}
    </MachineGroup>
    {unsaved.length ? <Notice error text={[m.main_machine_save_failed({ machines: joinList(unsaved.map((one) => one.name)) }), ...unsaved.map((one) => one.reason)].join('\n')} /> : null}
    {failures.map((one) => <Notice key={one.entry} error text={`${one.label}: ${one.reason}`} />)}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  machine: { width: 38, height: 38, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  dot: { position: 'absolute', right: -3, bottom: -3, width: 12, height: 12, borderWidth: 2, borderRadius: theme.base.radius.full },
  pill: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5],
    borderRadius: theme.base.radius.full, overflow: 'hidden' },
  panel: { padding: theme.base.space[4], gap: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  note: { marginTop: -8, fontSize: theme.base.text.xs, lineHeight: 19 },
  mini: { minHeight: 150 },
  item: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  itemIcon: { width: 40, height: 40, borderRadius: theme.base.radius.md, borderCurve: 'continuous', alignItems: 'center', justifyContent: 'center' },
  itemRow: { minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3] },
  box: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  inside: { gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3] },
  texts: { flex: 1, minWidth: 0 },
  strong: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 19 },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  stack: { gap: theme.base.space[2] },
  delete: { minHeight: 44, alignSelf: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[4] },
  off: { opacity: 0.35 },
  groupHead: { minHeight: 44, flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  group: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  checkAll: { minHeight: 44, justifyContent: 'center' },
  conflict: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
}));
