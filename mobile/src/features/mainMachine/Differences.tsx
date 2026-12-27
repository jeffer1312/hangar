import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { Alert, Pressable, Text, View } from 'react-native';
import { useReducedMotion, type SharedValue } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  DIFFERENCE_GROUPS, differenceGroup, differenceGroupText, isMissingDifference, isSimpleDifference, joinList, mainMachineConflicts, mainMachineEqualText, mainMachineFailures, mainMachineGate,
  mainMachineManualText, mainMachineProgress, missingSources, type DifferenceGroup, type MachineProgress, type MainMachineProgress, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { useServers } from '../../stores/servers';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineRow, type MachineView } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { GhostButton, MainButton, useMachineIcons } from './MainMachineGate';
import { lapMs, MiniStage, type MiniStop } from './Stage';
import {
  differenceCards, ignoreDifferences, saveChoice, seenConflicts, sendDifferences, useMainMachine, type CardState, type DifferenceCard,
} from './store';

const ITEM_ICON: Record<string, IconName> = {
  claude_instructions: 'FileText', claude_skills: 'Blocks', claude_agents: 'Bot', claude_hooks: 'Webhook', claude_plugins: 'Puzzle', claude_mcp: 'Plug',
  claude_env: 'Variable', claude_settings: 'Settings', codex: 'Terminal', engines: 'Cpu', api_keys: 'Key', hangar_prefs: 'SlidersHorizontal', hangar_settings: 'SlidersHorizontal',
};
const GROUP_ICON: Record<DifferenceGroup, IconName> = { keys: 'Key', skills: 'Blocks', plugins: 'Puzzle', agents: 'Bot', other: 'SlidersHorizontal' };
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
    default: return machine.reason || (machine.differences ? m.main_machine_unequal_text() : m.main_machine_up_to_date());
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

/** A pílula de uma máquina: a principal, se falta igualar, ou que acabou de ficar igual. */
export function machinePill(machine: MachineProgress, cards: readonly DifferenceCard[]): { pill?: string; tone: PillTone } {
  if (machine.role === 'main') return { pill: m.main_machine_badge(), tone: 'accent' };
  if (machine.state === 'unlinked') return { pill: m.main_machine_unlinked(), tone: 'warning' };
  if (machine.differences) return { pill: mainMachineEqualText(false), tone: 'warning' };
  const sent = cards.some((card) => card.state === 'done' && card.difference.machines.some((one) => one.server === machine.server));
  return { pill: sent ? mainMachineEqualText(true) : undefined, tone: 'success' };
}

// ---- Diferenças ----

/** O envio fica na tela até o ícone passar por todo o caminho (`lap`); com `repeat`, até o fim da viagem em que ele está. */
function useShown(state: CardState, lap: number, repeat = false): CardState {
  const still = useReducedMotion();
  const [shown, setShown] = useState(state);
  const since = useRef(Date.now());
  useEffect(() => {
    if (state === shown) return;
    if (state === 'sending') { since.current = Date.now(); setShown(state); return; }
    const land = () => {
      setShown(state);
      if (shown === 'sending') { if (state === 'done') haptic.success(); else if (state === 'failed') haptic.error(); }
    };
    const gone = Date.now() - since.current;
    const left = shown === 'sending' && !still && lap && (repeat || gone < lap) ? lap - (gone % lap) : 0;
    if (left <= 0) { land(); return; }
    const timer = setTimeout(land, left);
    return () => clearTimeout(timer);
  }, [state, shown, lap, repeat, still]);
  return shown;
}

const optionOf = (card: DifferenceCard) => card.option ?? card.difference.options.find((one) => one.keep !== 'delete');

/** De onde o item sai, a principal e quem recebe. */
export function miniStops(card: DifferenceCard, progress: MainMachineProgress, icons: Record<string, IconName>): MiniStop[] {
  const on = progress.machines.filter((machine) => machine.role !== 'apart');
  const main = on.find((machine) => machine.role === 'main');
  const option = optionOf(card);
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
function ItemLine({ card, state, titled = true }: { card: DifferenceCard; state: CardState; titled?: boolean }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const { difference } = card;
  const done = state === 'done';
  const text = state === 'sending' ? deleting(card) ? m.main_machine_deleting() : m.main_machine_sending() : done ? deleting(card) ? m.main_machine_deleted_all() : m.main_machine_sent_all()
    : difference.kind === 'new' ? difference.detail : difference.kind === 'gone' && !titled ? difference.title : joinList(difference.machines.map((one) => one.name));
  return <>
    <View style={[styles.itemIcon, { backgroundColor: c.accentDim }]}><Icon name={itemIcon(difference.item)} size={20} color={c.accentText} /></View>
    <View style={styles.texts}>
      <Text style={[styles.strong, { color: c.text }]}>{difference.name}</Text>
      <Text style={[styles.small, { color: done ? theme.tokens.status.success : c.muted }]}>{text}</Text>
    </View>
  </>;
}

/** "⋯": guarda o "Apagar em todas", que só acontece depois de confirmar. */
function MoreButton({ card, state, onDelete }: { card: DifferenceCard; state: CardState; onDelete?: () => void }) {
  const c = useSettingsColors();
  const { difference } = card;
  const option = difference.options.find((one) => one.keep === 'delete');
  if (!option || (state !== 'idle' && state !== 'failed')) return null;
  // O programa de um plugin não tem cópia: para voltar, instala-se de novo.
  const effect = difference.entry.startsWith('claude_plugins/') ? m.main_machine_delete_confirm_plugin() : m.main_machine_delete_confirm_body();
  const confirm = () => Alert.alert(m.main_machine_delete_confirm_title({ name: difference.name }), effect, [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: option.text, style: 'destructive', onPress: () => { haptic.selection(); onDelete?.(); void sendDifferences([{ difference, option }]); } },
  ]);
  return <Pressable accessibilityRole="button" accessibilityLabel={m.main_machine_more({ name: difference.name })} onPress={confirm} style={styles.more}>
    <Icon name="Ellipsis" size={18} color={c.faint} />
  </Pressable>;
}

/** Os botões de uma diferença. Com mais de uma versão, ou apagada, a pessoa escolhe qual vale. */
function Choices({ card, state }: { card: DifferenceCard; state: CardState }) {
  const { difference } = card;
  const { options } = difference;
  const single = isSimpleDifference(difference) ? options[0] : null;
  const send = (option: (typeof options)[number]) => { haptic.selection(); void sendDifferences([{ difference, option }]); };
  // "Tentar de novo" repete o que falhou: o envio, ou o "Deixar como está". Se pode ter sido o "Apagar em todas", este botão mandaria o item às outras.
  const erasing = card.option ? card.option.keep === 'delete' : options.some((option) => option.keep === 'delete');
  const again = state === 'failed' && (card.leave || !erasing) ? m.main_machine_retry() : null;
  const leave = <GhostButton label={(card.leave && again) || m.main_machine_leave()} disabled={state !== 'idle' && state !== 'failed'} onPress={() => { haptic.selection(); void ignoreDifferences([difference]); }} />;
  if (state === 'sending' || state === 'done') return <View style={styles.actions}>{leave}
    <MainButton compact label={state === 'done' ? deleting(card) ? m.main_machine_deleted() : m.main_machine_synced() : deleting(card) ? m.main_machine_deleting() : m.main_machine_sending()} look={state === 'done' ? 'done' : 'busy'} />
  </View>;
  if (single) return <View style={styles.actions}>{leave}
    <MainButton compact label={(!card.leave && again) || single.text} look={state === 'leaving' ? 'off' : 'accent'} onPress={state === 'leaving' ? undefined : () => send(single)} />
  </View>;
  return <View style={styles.stack}>
    {options.filter((option) => option.keep !== 'delete').map((option) => <View key={`${option.keep}:${option.server}`} style={styles.actions}>
      <GhostButton label={option.text} disabled={state === 'leaving'} onPress={() => send(option)} />
    </View>)}
    <View style={styles.actions}>{leave}</View>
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
  const state = useShown(card.state, still ? 0 : lapMs(stops.length));
  return <View style={[styles.panel, { backgroundColor: c.inset, borderColor: c.border }]}>
    <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{card.difference.title}</Text>
    <Text style={[styles.note, { color: c.muted }]}>{explain(card)}</Text>
    <View style={styles.mini} onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
      {width ? <MiniStage stops={stops} icons={[itemIcon(card.difference.item)]} state={!still && (state === 'sending' || state === 'done') ? state : 'idle'} width={width} clock={clock} /> : null}
    </View>
    <View style={[styles.item, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}><ItemLine card={card} state={state} /><MoreButton card={card} state={state} /></View>
    {state === 'failed' ? <Failures card={card} /> : null}
    <Choices card={card} state={state} />
  </View>;
}

const waiting = (card: DifferenceCard) => card.state === 'idle' || card.state === 'failed';
const TRIPS = 30;

/** Uma linha que abre: um tipo de ajuste, ou as versões diferentes. */
function GroupRow({ icon, label, cards, failed, open, first, onPress }: {
  icon: IconName; label: string; cards: readonly DifferenceCard[]; failed?: string; open: boolean; first: boolean; onPress: () => void;
}) {
  const c = useSettingsColors();
  const { status } = useUnistyles().theme.tokens;
  const done = cards.filter((card) => card.state === 'done').length;
  const sent = done + cards.filter((card) => card.state === 'sending').length;
  const all = done === cards.length;
  const count = sent > done ? m.main_machine_group_progress({ done, total: sent }) : String(cards.length - done);
  return <Pressable accessibilityRole="button" accessibilityLabel={[label, failed, all ? mainMachineEqualText(true) : count].filter(Boolean).join(', ')} accessibilityState={{ expanded: open }}
    onPress={onPress} style={({ pressed }) => [styles.groupRow, !first && { borderTopWidth: 1, borderColor: c.border }, pressed && { backgroundColor: c.hover }]}>
    <Icon name={icon} size={18} color={c.muted} />
    <View style={styles.texts}>
      <Text style={[styles.groupName, { color: c.text }]}>{label}</Text>
      {failed ? <Text style={[styles.small, { color: status.warning }]}>{failed}</Text> : null}
    </View>
    {all ? <Icon name="Check" size={18} color={status.success} /> : <>
      <Text style={[styles.count, { color: c.muted }]}>{count}</Text>
      <DisclosureChevron open={open} size={18} color={c.faint} />
    </>}
  </Pressable>;
}

/** Um item que falta em alguma: vem marcado, e desmarcar é deixar de fora. */
function MissingRow({ card, on, onToggle, onDelete }: { card: DifferenceCard; on: boolean; onToggle: () => void; onDelete: () => void }) {
  const c = useSettingsColors();
  const { status } = useUnistyles().theme.tokens;
  const { state, difference } = card;
  const free = waiting(card);
  const text = state === 'sending' ? deleting(card) ? m.main_machine_deleting() : m.main_machine_copying() 
    : state === 'done' ? deleting(card) ? m.main_machine_deleted_all() : m.main_machine_sent_all() : difference.detail;
  return <View>
    <View style={styles.missing}>
      <Pressable accessibilityRole="checkbox" accessibilityLabel={difference.name} accessibilityValue={{ text }} accessibilityState={{ checked: on, disabled: !free }} disabled={!free} onPress={onToggle} style={styles.missingMain}>
        {state === 'done' ? <Icon name="Check" size={20} color={status.success} /> : <Icon name={on ? 'SquareCheck' : 'Square'} size={20} color={on ? c.accent : c.faint} />}
        <View style={styles.texts}>
          <Text style={[styles.body, { color: c.text }]}>{difference.name}</Text>
          <Text style={[styles.small, { color: c.muted }]}>{text}</Text>
        </View>
      </Pressable>
      <MoreButton card={card} state={state} onDelete={onDelete} />
    </View>
    {state === 'failed' ? <View style={styles.inside}><Failures card={card} /></View> : null}
  </View>;
}

/** O que existe em mais de uma máquina e não é igual: nada vai sem a pessoa dizer qual versão vale. */
function VersionChoices({ cards, main, explained }: { cards: readonly DifferenceCard[]; main: string; explained: boolean }) {
  const c = useSettingsColors();
  const [open, setOpen] = useState<string | null>(null);
  const mains = cards.flatMap((card) => {
    const option = waiting(card) && card.difference.kind === 'changed' ? card.difference.options.find((one) => one.keep === 'main') : undefined;
    return option ? [{ difference: card.difference, option }] : [];
  });
  const confirmMain = () => Alert.alert(m.main_machine_choices_main_confirm_title({ machine: main, count: mains.length }), m.main_machine_choices_main_confirm_body(), [
    { text: m.comum_cancelar(), style: 'cancel' },
    { text: m.main_machine_choices_main_go(), onPress: () => { haptic.selection(); void sendDifferences(mains); } },
  ]);
  return <View style={styles.versions}>
    {explained ? null : <Text style={[styles.small, { color: c.muted }]}>{m.main_machine_choices_body()}</Text>}
    {mains.length > 1 ? <View style={styles.actions}><GhostButton label={m.main_machine_choices_main({ machine: main })} onPress={confirmMain} /></View> : null}
    {cards.map((card) => {
      const { entry, name, kind, title, detail } = card.difference;
      const free = waiting(card);
      const shown = free && open === entry;
      return <View key={entry} style={[styles.box, { borderColor: c.border }]}>
        <View style={styles.missing}>
          <Pressable accessibilityRole="button" accessibilityLabel={name} accessibilityState={{ expanded: shown, disabled: !free }} disabled={!free}
            onPress={() => setOpen(shown ? null : entry)} style={styles.itemRow}>
            <ItemLine card={card} state={card.state} titled={false} />
            {free ? <Icon name={shown ? 'ChevronUp' : 'ChevronDown'} size={18} color={c.faint} /> : null}
          </Pressable>
          <MoreButton card={card} state={card.state} />
        </View>
        {card.state === 'failed' ? <View style={styles.inside}><Failures card={card} /></View> : null}
        {shown ? <View style={styles.inside}>
          <Text style={[styles.small, { color: c.muted }]}>{kind === 'gone' ? `${title}. ${detail}` : detail}</Text>
          <Choices card={card} state={card.state} />
        </View> : null}
      </View>;
    })}
  </View>;
}

/** Várias: uma pergunta só no alto, e embaixo o que falta por tipo, para quem quiser ver ou deixar algo de fora. */
function MatchPanel({ cards, progress, icons, clock }: { cards: readonly DifferenceCard[]; progress: MainMachineProgress; icons: Record<string, IconName>; clock: SharedValue<number> }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [width, setWidth] = useState(0);
  const missing = cards.filter((card) => isMissingDifference(card.difference));
  const versions = cards.filter((card) => !isMissingDifference(card.difference));
  const reads = useMainMachine((s) => s.reads);
  // Quem mandou apagar não quer o item copiado, mesmo que apagar tenha falhado.
  const [skipped, setSkipped] = useState<readonly string[]>(() => missing.filter(deleting).map((card) => card.difference.entry));
  const [open, setOpen] = useState<string | null>(null);
  // Fora da lista do app, o identificador dela.
  const main = progress.machines.find((machine) => machine.role === 'main')?.name ?? progress.choice?.main ?? '';
  const chosen = missing.filter((card) => waiting(card) && !skipped.includes(card.difference.entry));
  // A máquina que desligou no meio não segura o que ainda dá para copiar das outras.
  const flying = missing.some((card) => card.state === 'sending' && !deleting(card) && (!chosen.length || reads[card.option?.server ?? '']?.state !== 'offline'));
  const real: CardState = flying ? 'sending' : missing.some((card) => card.state === 'failed') ? 'failed' : cards.every((card) => card.state === 'done') ? 'done' : 'idle';
  const from = missing.find((card) => optionOf(card)?.keep === 'here') ?? missing[0] ?? versions[0];
  const stops = miniStops(from, progress, icons);
  const back = stops.length > 2 && missing.some((card) => { const option = optionOf(card); return option?.keep === 'main' || option?.server !== stops[0].id; });
  const state = useShown(real, lapMs(stops.length), true);
  const groups = DIFFERENCE_GROUPS.map((group) => ({ group, cards: missing.filter((card) => differenceGroup(card.difference.item) === group) })).filter((one) => one.cards.length);
  // Os tipos desta cópia, também os que já chegaram: a lista não pode mudar com um ícone no meio do caminho.
  const moving = groups.filter((one) => one.cards.some((card) => (card.state === 'sending' || card.state === 'done') && !deleting(card)));
  const travel = moving.length ? moving.map((one) => GROUP_ICON[one.group]) : (['Blocks'] as const);
  const busy = state === 'sending';
  const equal = state === 'done';
  const undecided = (card: DifferenceCard) => waiting(card) || card.state === 'leaving';
  const left = missing.filter(undecided).map((card) => card.difference);
  const sending = cards.filter((card) => card.state === 'sending');
  const [title, body] = busy ? [m.main_machine_copying_title(), m.main_machine_copying_body()]
    : equal ? [mainMachineEqualText(true), m.main_machine_equal_body()]
    : left.length ? [m.main_machine_match_title(), m.main_machine_match_body({ machines: missingSources(left, main) })]
    : versions.some(undecided) ? missing.some((card) => !deleting(card)) ? [m.main_machine_copied_title(), m.main_machine_copied_body()] : [m.main_machine_choices_title(), m.main_machine_choices_body()]
    : sending.length && sending.every(deleting) ? [m.main_machine_deleting(), m.main_machine_copying_body()]
    : [m.main_machine_copying_title(), m.main_machine_copying_body()];
  const skip = (entry: string, out: boolean) => setSkipped((list) => (out ? [...new Set([...list, entry])] : list.filter((one) => one !== entry)));
  const toggleOpen = (id: string) => { haptic.selection(); setOpen((now) => (now === id ? null : id)); };
  const failedText = (list: readonly DifferenceCard[]) => {
    const count = list.filter((card) => card.state === 'failed').length;
    return !count ? undefined : count === 1 ? m.main_machine_group_failed_one() : m.main_machine_group_failed_many({ count });
  };
  return <View style={[styles.panel, { backgroundColor: c.inset, borderColor: c.border }]}>
    <View style={styles.mini} onLayout={(event) => setWidth(event.nativeEvent.layout.width)}>
      {width ? <MiniStage stops={stops} icons={travel} state={busy ? 'sending' : equal ? 'done' : 'idle'} width={width} clock={clock} laps={TRIPS} back={back} /> : null}
    </View>
    <View accessibilityLiveRegion="polite" style={styles.lead}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
      <Text style={[styles.body, { color: c.muted }]}>{body}</Text>
    </View>
    {busy || left.length ? <>
      <View style={styles.actions}>
        <MainButton compact label={busy ? m.main_machine_copying() : m.main_machine_match_go()} look={busy ? 'busy' : chosen.length ? 'accent' : 'off'} onPress={busy || !chosen.length ? undefined
          : () => { haptic.selection(); setOpen(null); void sendDifferences(chosen.map((card) => ({ difference: card.difference, option: card.difference.options[0] }))); }} />
        {busy ? <View style={styles.space} /> : <GhostButton label={m.main_machine_leave()} disabled={!missing.some(waiting)} onPress={() => { haptic.selection(); void ignoreDifferences(left); }} />}
      </View>
      <Text style={[styles.small, { color: c.muted }]}>{busy || chosen.length ? m.main_machine_match_note() : m.main_machine_match_none()}</Text>
    </> : null}
    {groups.length ? <View style={[styles.groups, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
      {groups.map(({ group, cards: list }, index) => <View key={group}>
        <GroupRow icon={GROUP_ICON[group]} label={differenceGroupText(group)} cards={list} failed={failedText(list)} open={open === group} first={!index} onPress={() => toggleOpen(group)} />
        {open === group ? list.map((card) => {
          const { entry } = card.difference;
          const out = skipped.includes(entry);
          return <MissingRow key={entry} card={card} on={!out} onToggle={() => { haptic.selection(); skip(entry, !out); }} onDelete={() => skip(entry, true)} />;
        }) : null}
      </View>)}
    </View> : null}
    {versions.length && groups.length ? <View style={[styles.groups, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
      <GroupRow icon="GitCompare" label={m.main_machine_choices()} cards={versions} failed={failedText(versions)} open={open === 'versions'} first onPress={() => toggleOpen('versions')} />
      {open === 'versions' ? <VersionChoices cards={versions} main={main} explained={false} /> : null}
    </View> : versions.length ? <VersionChoices cards={versions} main={main} explained /> : null}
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
      : cards.length ? <MatchPanel cards={cards} progress={progress} icons={icons} clock={clock} /> : null}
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
  itemRow: { flex: 1, minHeight: 56, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], padding: theme.base.space[3] },
  box: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  inside: { gap: theme.base.space[2], paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[3] },
  texts: { flex: 1, minWidth: 0 },
  strong: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  small: { fontSize: theme.base.text.xs, lineHeight: 19 },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  stack: { gap: theme.base.space[2] },
  more: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  lead: { gap: theme.base.space[1] },
  space: { flex: 1 },
  groups: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  groupRow: { minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  groupName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  count: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
  missing: { flexDirection: 'row', alignItems: 'center' },
  missingMain: { flex: 1, minHeight: 48, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingLeft: theme.base.space[3], paddingVertical: theme.base.space[1] },
  versions: { gap: theme.base.space[2], padding: theme.base.space[2] },
  conflict: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
}));
