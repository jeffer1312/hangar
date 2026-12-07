import { memo } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { machineMoveLine, type AggSession, type MachineMoveTone } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { moveBackHere, useMachineName } from './machines';

/** A fase da mudança de máquina na linha da sessão; `plain` tira o "Voltar aqui" (aba do tablet, sem toque próprio). */
export const MachineMovePhase = memo(function MachineMovePhase({ session, plain = false }: { session: AggSession; plain?: boolean }) {
  const { theme } = useUnistyles();
  const machine = useMachineName(session.handoff?.machine ?? '');
  const line = machineMoveLine(session.handoff, machine);
  if (!line) return null;
  const color: Record<MachineMoveTone, string> = {
    progress: theme.tokens.accent.base, failed: theme.tokens.status.error, uncertain: theme.tokens.status.warning, done: theme.tokens.text.muted,
  };
  const back = !plain && line.canBack && line.moveId ? line.moveId : null;
  return (
    <View style={styles.row}>
      <Text style={[styles.text, { color: color[line.tone] }]} numberOfLines={plain ? 1 : 2}>{line.text}</Text>
      {back ? (
        <Pressable onPress={() => void moveBackHere(session.serverId, back, machine)} hitSlop={10} accessibilityRole="button"
          accessibilityLabel={m.machine_move_back()} style={styles.back}>
          <Text style={[styles.text, styles.link, { color: theme.tokens.status.warning }]}>{m.machine_move_back()}</Text>
        </Pressable>
      ) : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', flexWrap: 'wrap', columnGap: theme.base.space[2], minWidth: 0 },
  text: { fontSize: theme.base.text.xs, lineHeight: 18, flexShrink: 1 },
  link: { fontWeight: theme.base.weight.semibold, textDecorationLine: 'underline' },
  back: { minHeight: 24, justifyContent: 'center' },
}));
