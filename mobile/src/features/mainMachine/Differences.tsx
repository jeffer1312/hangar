import { memo, useMemo, useState, type ReactNode } from 'react';
import { Alert, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  decisionCards, decisionCardTitle, fmtWhen, joinList, mainMachineConflicts, mainMachineDifferences, mainMachineFailures, mainMachineGate, mainMachineName, mainMachineProgress,
  machineSendCountText,
  type MachineProgress, type MainMachineProgress, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { MachineGroup, MachineRow, type MachineView } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { doneBody, ProgressCard, undoFailureText, undoneBody, useDecisionRun } from './Decide';
import { GhostButton, MainButton } from './MainMachineGate';
import { openDecision, saveChoice, seenConflicts, tapStates, undoDecision, useMainMachine } from './store';

/** O andamento de todas, do jeito que as telas de Máquinas mostram. */
export function useMainMachineOverview(): { servers: Server[]; progress: MainMachineProgress } {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const failed = useMainMachine((s) => s.failed);
  const remembered = useMainMachine((s) => s.remembered);
  const progress = useMemo(() => mainMachineProgress(servers, reads, remembered, failed), [servers, reads, remembered, failed]);
  return { servers, progress };
}

/** As máquinas em que algo mandado por aqui acabou de chegar. */
export function useJustEqual(): ReadonlySet<string> {
  const servers = useServers((s) => s.servers);
  const reads = useMainMachine((s) => s.reads);
  const taps = useMainMachine((s) => s.taps);
  return useMemo(() => {
    const states = tapStates(servers, reads, taps);
    return new Set(Object.values(taps).flatMap(({ server, difference, waits }) => (server && states[difference.entry]?.state === 'done' ? waits : [])));
  }, [servers, reads, taps]);
}

// ---- A linha da máquina ----

/** `missing`: quantos tipos da principal faltam nela. */
export function machineStateText(machine: MachineProgress, missing = 0): string {
  if (missing && machine.state !== 'sending' && machine.state !== 'unlinked' && !machine.reason) return machineSendCountText(missing);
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

/** A pílula de uma máquina: a principal, se falta enviar ou decidir, ou que acabou de ficar igual. */
export function machinePill(machine: MachineProgress, equal: ReadonlySet<string>, missing = 0): { pill?: string; tone: PillTone } {
  if (machine.role === 'main') return { pill: m.main_machine_badge(), tone: 'accent' };
  if (machine.state === 'unlinked') return { pill: m.main_machine_unlinked(), tone: 'warning' };
  if (missing) return { pill: m.main_machine_send_missing(), tone: 'warning' };
  if (machine.differences) return { pill: m.main_machine_decide_pending(), tone: 'warning' };
  return { pill: equal.has(machine.server) ? m.main_machine_all_equal() : undefined, tone: 'success' };
}

// ---- Diferenças ----

function Panel({ title, body, children }: { title: string; body?: string; children?: ReactNode }) {
  const c = useSettingsColors();
  return <View style={[styles.panel, { backgroundColor: c.inset, borderColor: c.border }]}>
    <View accessibilityLiveRegion="polite" style={styles.lead}>
      <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>{title}</Text>
      {body ? <Text style={[styles.body, { color: c.muted }]}>{body}</Text> : null}
    </View>
    {children}
  </View>;
}

const open = () => { haptic.selection(); openDecision(); };

/** A última confirmação, enquanto a principal a guarda. A que outro aparelho desfez não tem mais o que oferecer. */
function LastChange({ undo, undone, undoError, batch }: Pick<ReturnType<typeof useDecisionRun>, 'undo' | 'undone' | 'undoError' | 'batch'>) {
  const state = undone && undone !== 'failed' ? undone : batch?.state;
  const id = undo?.batch ?? batch?.id;
  if (!state || !id || (state === 'undone' && !undo)) return undoError ? <Notice error text={undoError} /> : null;
  const [title, body] = state === 'undoing' ? [m.main_machine_decide_undoing(), m.main_machine_copying_body()]
    : state === 'partial' ? [m.main_machine_decide_undo_partial(), undoneBody(batch)]
      : state === 'undone' ? [m.main_machine_decide_undone(), undoneBody(batch)] : [m.main_machine_decide_last({ when: fmtWhen((batch?.at ?? 0) / 1000) }), undefined];
  return <Panel title={title} body={body}>
    {batch?.failures.map((one) => <Notice key={`${one.server}:${one.entry}`} error text={undoFailureText(one)} />)}
    {undoError ? <Notice error text={undoError} /> : null}
    {batch?.undoable && (state === 'applied' || state === 'partial') ? <View style={styles.actions}>
      <GhostButton label={m.main_machine_decide_undo()} onPress={() => { haptic.selection(); void undoDecision(id); }} />
    </View> : null}
  </Panel>;
}

/** O que falta decidir, o que está sendo feito e a última mudança. */
function Decisions() {
  const c = useSettingsColors();
  const { servers, reads, run, progress, undo, undone, undoError, batch } = useDecisionRun();
  const stayFailed = useMainMachine((s) => s.stayFailed);
  const main = useMemo(() => mainMachineName(servers, reads), [servers, reads]);
  const cards = useMemo(() => decisionCards(mainMachineDifferences(servers, reads), main), [servers, reads, main]);
  // O que a principal tem e falta numa máquina se envia na tela dela; aqui fica o que pede uma escolha.
  const asks = cards.some(({ kind }) => kind !== 'from_main') || (cards.length > 0 && Object.values(reads).some((read) => read.state === 'ok' && !read.view.sends));
  const last = <LastChange undo={undo} undone={undone} undoError={undoError} batch={batch} />;
  const missed = stayFailed.map((one) => <Notice key={one.server} error text={[`${one.name}: ${one.reason}`, one.detail].filter(Boolean).join('\n')} />);
  if (run && progress && (!undone || undone === 'failed')) {
    const [title, body] = progress.state === 'sending' ? [m.main_machine_decide_doing(), m.main_machine_copying_body()]
      : progress.state === 'failed' ? [m.main_machine_decide_partial(), m.main_machine_decide_partial_body()] : [m.main_machine_decide_done(), doneBody(servers, reads)];
    return <>
      <Panel title={title} body={body}>
        {progress.lines.map((line) => <ProgressCard key={line.line.effect} progress={line} />)}
        <View style={styles.actions}><GhostButton label={m.main_machine_decide_see()} onPress={open} /></View>
      </Panel>
      {progress.state === 'sending' ? null : last}
    </>;
  }
  return <>
    {asks && undone !== 'undoing' ? <Panel title={m.main_machine_decide_pending()} body={m.main_machine_decide_panel_body()}>
      <Text style={[styles.body, { color: c.text }]}>{joinList(cards.map((card) => decisionCardTitle(card, main)))}</Text>
      {missed}
      <View style={styles.actions}><MainButton compact label={m.main_machine_decide_open()} look="accent" onPress={open} /></View>
    </Panel> : missed}
    {last}
  </>;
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
export function MachineDifferences() {
  return <><Conflicts /><Decisions /></>;
}

// ---- No detalhe da máquina ----

/** Tornar principal, separar ou voltar a receber, e o que não chegou nesta máquina. `sending`: o envio já está no alto da tela. */
export function MachineSync({ server, onNavigate, sending = false }: { server: Server; onNavigate: (view: MachineView) => void; sending?: boolean }) {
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
      {machine && (!sending || machine.state === 'unlinked') ? <MachineRow title={machine.role === 'main' ? m.main_machine_badge() : m.main_machine_sync_title()} description={machine.state === 'unlinked' ? machine.reason : machineStateText(machine)}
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
  texts: { flex: 1, minWidth: 0 },
  small: { fontSize: theme.base.text.xs, lineHeight: 19 },
  body: { fontSize: theme.base.text.sm, lineHeight: 21 },
  actions: { flexDirection: 'row', gap: theme.base.space[3] },
  lead: { gap: theme.base.space[1] },
  conflict: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
}));
