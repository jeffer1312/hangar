import { useEffect, useRef, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { machineMoveLine, type AggSession, type MachineMovePhase } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useSessions } from '../../stores/sessions';
import { cancelMove, moveBackHere, serverOfMachine, useMachineName } from './machines';

/** Faixa da conversa durante a mudança de máquina: a fase, e Cancelar (na espera do turno) ou Voltar aqui (destino mudo). */
export function MachineMoveBand({ row }: { row: AggSession }) {
  const { theme } = useUnistyles();
  const machine = useMachineName(row.handoff?.machine ?? '');
  const [busy, setBusy] = useState(false);
  const line = machineMoveLine(row.handoff, machine);
  if (!line) return null;
  const run = (action: Promise<void>) => { setBusy(true); void action.finally(() => setBusy(false)); };
  const button = line.canCancel ? { label: m.machine_move_cancel(), onPress: () => run(cancelMove(row.serverId, row.name)) }
    : line.canBack && line.moveId ? { label: m.machine_move_back(), onPress: () => run(moveBackHere(row.serverId, line.moveId!, machine)) } : null;
  const color = line.tone === 'failed' ? theme.tokens.status.error : line.tone === 'uncertain' ? theme.tokens.status.warning : theme.tokens.text.primary;
  return (
    <View style={styles.wrap}>
      <Text style={[styles.title, { color }]} numberOfLines={3} accessibilityLiveRegion="polite">{line.text}</Text>
      {button ? (
        <Pressable onPress={button.onPress} disabled={busy} accessibilityRole="button" accessibilityState={{ disabled: busy, busy }}
          style={({ pressed }) => [styles.btn, pressed && styles.pressed, busy && styles.off]}>
          <Text style={styles.btnText}>{button.label}</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

const LEAVING: readonly (MachineMovePhase | null)[] = ['closing_source', 'complete'];

/** Concluída a mudança, a conversa aberta passa para a mesma sessão na outra máquina. */
export function useFollowMachineMove(name: string, row: AggSession | null) {
  const router = useRouter();
  const last = useRef<{ machine: string; phase: MachineMovePhase | null } | null>(null);
  const machine = row?.handoff?.machine ?? null;
  const phase = row?.handoff?.move_phase ?? null;
  useEffect(() => {
    if (machine) last.current = { machine, phase };
    else if (row) last.current = null;
    const prev = last.current;
    if (!prev || !LEAVING.includes(prev.phase) || (machine && phase !== 'complete')) return;
    // Sem ver `complete`, a linha sumir daqui não basta (soluço da lista, fechamento que falhou): espera a sessão aparecer lá.
    const done = prev.phase === 'complete';
    let cancelled = false;
    let unsubscribe = () => {};
    void serverOfMachine(prev.machine).then((target) => {
      if (cancelled || !target) return;
      const there = (s: ReturnType<typeof useSessions.getState>) => s.rows.some((r) => r.serverId === target.id && r.name === name);
      const go = () => {
        unsubscribe();
        last.current = null;
        router.replace(`/s/${encodeURIComponent(target.id)}/${encodeURIComponent(name)}` as never);
      };
      if (done || there(useSessions.getState())) go();
      else unsubscribe = useSessions.subscribe((s) => { if (there(s)) go(); });
    });
    return () => { cancelled = true; unsubscribe(); };
  }, [machine, phase, !!row, name, router]);
}

const styles = StyleSheet.create((theme) => ({
  wrap: {
    flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[2],
    paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[3], borderWidth: 1, borderLeftWidth: 3,
    borderColor: theme.tokens.border.default, borderLeftColor: theme.tokens.accent.base, borderRadius: theme.base.radius.md,
  },
  title: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  btn: {
    minHeight: 44, paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg,
    borderColor: theme.tokens.border.default, alignItems: 'center', justifyContent: 'center',
  },
  btnText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  pressed: { backgroundColor: theme.tokens.bg.hover },
  off: { opacity: 0.45 },
}));
