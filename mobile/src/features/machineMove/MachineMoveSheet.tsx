import { useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/react/shallow';
import {
  fmtBytes, getMachineMovePreview, machineIdOf, machineLabel, machineMoveCandidate, machineMoveConversationText, machineMoveErrorText, machineMoveWarnings,
  serverColor, startMachineMove, tagHex, type MachineMoveCandidateState, type MachineMovePreview,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { moveMachines } from './machines';

type Candidate = MachineMoveCandidateState & { id?: string };

const ROUTE_TEXT = { lan: m.machine_move_route_lan, saved: m.machine_move_route_saved, connect: m.machine_move_route_connect };

/** A janela "Continuar em outra máquina": as máquinas do dono, a prévia da escolhida e o pedido à máquina da sessão. */
export function MachineMoveSheet({ serverId, name, onDone }: { serverId: string; name: string; onDone: () => void }) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const all = useServers((s) => s.servers);
  const here = all.find((s) => s.id === serverId) ?? null;
  const targets = useMemo(() => moveMachines(all).filter((s) => s.id !== serverId), [all, serverId]);
  const tags = useSessions(useShallow((s) => targets.map((t) => s.tags?.[t.id] ?? null)));
  const offline = useSessions(useShallow((s) => targets.map((t) => s.byServer.find((b) => b.server.id === t.id)?.error === 'offline')));
  const open = useSessions(useShallow((s) => targets.map((t) => listedRows(s.byServer.find((b) => b.server.id === t.id)?.sessions)?.length ?? 0)));
  const sessionGone = useSessions((s) => !!s.byServer.find((b) => b.server.id === serverId)?.loaded
    && !s.rows.some((r) => r.serverId === serverId && r.name === name));
  const [candidates, setCandidates] = useState<Record<string, Candidate>>({});
  const [oldHere, setOldHere] = useState(false);
  const [picked, setPicked] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const [sendError, setSendError] = useState('');
  const [retry, setRetry] = useState(0);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);

  const targetKey = targets.map((t) => t.id).join('|');
  const offlineKey = offline.join('|');
  useEffect(() => {
    if (!here) return;
    let active = true;
    setOldHere(false);
    const set = (id: string, c: Candidate) => { if (active) setCandidates((prev) => ({ ...prev, [id]: c })); };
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
    const c: Candidate = offline[i] ? { state: 'offline' } : candidates[t.id] ?? { state: 'loading' };
    const status = machineMoveCandidate(c, open[i] ?? 0);
    return { server: t, label: machineLabel(t, tags[i]), color: tagHex(tags[i]?.machine?.color) ?? serverColor(t.id), c, ...status };
  });
  const chosen = rows.find((r) => r.server.id === picked && r.selectable) ?? rows.find((r) => r.selectable) ?? null;
  const preview: MachineMovePreview | null = chosen?.c.state === 'ready' ? chosen.c.preview : null;
  const settled = rows.length > 0 && rows.every((r) => r.c.state !== 'loading');
  const allFailed = settled && rows.every((r) => r.c.state === 'failed' || r.c.state === 'offline');

  const go = async () => {
    if (!here || !chosen?.c.id || sending) return;
    setSending(true);
    setSendError('');
    try {
      await startMachineMove(here, name, chosen.c.id);
      toast.ok(m.machine_move_started({ machine: chosen.label }));
      onDone();
    } catch (e) {
      if (mounted.current) setSendError(machineMoveErrorText(e));
    } finally {
      if (mounted.current) setSending(false);
    }
  };

  const notice = (text: string, action?: { label: string; onPress: () => void }) => (
    <View style={styles.notice}>
      <Text style={styles.noticeText} accessibilityRole="alert">{text}</Text>
      {action ? <Pressable onPress={action.onPress} accessibilityRole="button" style={styles.secondary}>
        <Text style={styles.secondaryText}>{action.label}</Text>
      </Pressable> : null}
    </View>
  );
  if (!here || sessionGone) return notice(m.chat_sessao_encerrada());
  if (!targets.length) return notice(m.machine_move_empty());
  if (oldHere) return notice(m.machine_move_old_here({ machine: here.label }));
  if (allFailed) {
    const error = (rows.find((r) => r.c.state === 'failed') ?? rows[0]!).text;
    return notice(m.machine_move_error({ error }), { label: m.machine_move_retry(), onPress: () => { setCandidates({}); setRetry((n) => n + 1); } });
  }

  const line = (label: string, value: string) => (
    <View key={label} style={styles.line} accessible accessibilityLabel={`${label}: ${value}`}>
      <Text style={styles.lineLabel}>{label}</Text>
      <Text style={styles.lineValue} numberOfLines={2}>{value}</Text>
    </View>
  );
  const conversation = preview ? machineMoveConversationText(preview.conversation) : null;

  return (
    <ScrollView contentContainerStyle={[styles.content, { paddingBottom: insets.bottom + theme.base.space[4] }]}>
      <Text style={styles.section} accessibilityRole="header">{m.machine_move_machines()}</Text>
      {rows.map((r) => {
        const on = r === chosen;
        return (
          <Pressable key={r.server.id} disabled={!r.selectable} onPress={() => { haptic.selection(); setPicked(r.server.id); }}
            accessibilityRole="radio" accessibilityState={{ checked: on, disabled: !r.selectable }} accessibilityLabel={`${r.label}, ${r.text}`}
            style={[styles.card, on && { borderColor: theme.tokens.accent.base }, !r.selectable && styles.off]}>
            <View style={[styles.radio, on && { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.base }]} />
            <View style={styles.cardText}>
              <View style={styles.nameRow}>
                <View style={[styles.dot, { backgroundColor: r.color }]} />
                <Text style={styles.name} numberOfLines={1}>{r.label}</Text>
              </View>
              <Text style={styles.status} numberOfLines={2}>{r.text}</Text>
            </View>
            {r.c.state === 'loading' ? <ActivityIndicator color={theme.tokens.text.muted} /> : null}
          </Pressable>
        );
      })}
      {preview ? <>
        <Text style={[styles.section, styles.sectionGap]} accessibilityRole="header">{m.machine_move_goes()}</Text>
        {line(m.machine_move_branch(), preview.branch ?? m.machine_move_detached())}
        {line(m.machine_move_commits(), String(preview.local_commits))}
        {line(m.machine_move_changed(), `${preview.changed + preview.untracked} · ${fmtBytes(preview.bytes)}`)}
        {conversation ? line(m.machine_move_conversation(), conversation) : null}
        {preview.cwd_there ? line(m.machine_move_folder_there(), preview.cwd_there) : null}
        {preview.route ? line(m.machine_move_route(), ROUTE_TEXT[preview.route]()) : null}
        {preview.ignored_deleted.length ? <Text style={styles.danger}>{m.machine_move_deleted({ files: preview.ignored_deleted.join(', ') })}</Text> : null}
        {preview.ignored_left.length ? <Text style={styles.help}>
          {m.machine_move_left({ files: preview.ignored_left.map((f) => `${f.path} (${fmtBytes(f.bytes)})`).join(', ') })}
        </Text> : null}
        {machineMoveWarnings(preview).map((w) => <Text key={w} style={styles.help}>{w}</Text>)}
      </> : null}
      {sendError ? <Text style={styles.danger} accessibilityRole="alert">{sendError}</Text> : null}
      <Pressable onPress={() => void go()} disabled={!preview || sending} accessibilityRole="button"
        accessibilityState={{ disabled: !preview || sending, busy: sending }}
        style={({ pressed }) => [styles.primary, (!preview || sending) && styles.off, pressed && styles.pressed]}>
        {sending ? <ActivityIndicator color={theme.tokens.bg.base} /> : <Text style={styles.primaryText}>{m.machine_move_go()}</Text>}
      </Pressable>
    </ScrollView>
  );
}

const styles = StyleSheet.create((theme) => ({
  content: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[1], gap: theme.base.space[2] },
  section: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary, marginBottom: theme.base.space[1] },
  sectionGap: { marginTop: theme.base.space[3] },
  card: {
    flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], minHeight: 56, padding: theme.base.space[3],
    borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.lg,
  },
  radio: { width: 18, height: 18, marginTop: theme.base.space[0.5], borderRadius: theme.base.radius.full, borderWidth: 2, borderColor: theme.tokens.text.muted },
  cardText: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  nameRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  dot: { width: 10, height: 10, borderRadius: theme.base.radius.full },
  name: { flexShrink: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  status: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
  off: { opacity: 0.45 },
  line: {
    flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[3], paddingVertical: theme.base.space[2],
    borderBottomWidth: StyleSheet.hairlineWidth, borderBottomColor: theme.tokens.border.default,
  },
  lineLabel: { fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  lineValue: { flexShrink: 1, textAlign: 'right', fontSize: theme.base.text.base, color: theme.tokens.text.muted },
  danger: { fontSize: theme.base.text.sm, color: theme.tokens.status.error, marginTop: theme.base.space[1] },
  help: { fontSize: theme.base.text.sm, color: theme.tokens.text.muted },
  primary: {
    minHeight: 48, marginTop: theme.base.space[3], borderRadius: theme.base.radius.lg, alignItems: 'center', justifyContent: 'center',
    backgroundColor: theme.tokens.text.primary,
  },
  primaryText: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.bg.base },
  pressed: { opacity: 0.8 },
  notice: { padding: theme.base.space[4], gap: theme.base.space[3] },
  noticeText: { fontSize: theme.base.text.base, color: theme.tokens.text.secondary },
  secondary: {
    minHeight: 44, alignSelf: 'flex-start', paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg,
    borderColor: theme.tokens.border.default, justifyContent: 'center',
  },
  secondaryText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
}));
