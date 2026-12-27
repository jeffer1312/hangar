import { useState } from 'react';
import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { CompactLimitEditor, TextButton, tokensLabel, useCompactLimitEditable } from '../features/compactLimit/CompactLimit';
import { useTourAnchor } from '../features/tour/TourAnchor';
import { useSessions } from '../stores/sessions';
import * as m from '@hangar/core/src/paraglide/messages';

const thousands = (tokens: number) => Math.round(tokens / 1000);

/** O tamanho em que a conversa foi compactada; a janela só entra quando comporta esse tamanho. */
export function compactedText(tokens: number, total?: number | null): string {
  const at = tokensLabel(thousands(tokens));
  return total && total >= tokens ? m.notice_compacted_of({ at, total: tokensLabel(thousands(total)) }) : m.notice_compacted_at({ at });
}

/** Aviso de compactação automática: o tamanho e, na sessão do dono, o limite ali mesmo. */
export function CompactedLine({ tokens, serverId, sessionName, tour = false }: {
  tokens: number; serverId?: string; sessionName?: string;
  /** Só o último aviso da conversa leva a dica do tour. */
  tour?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const session = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === sessionName));
  const total = session?.context?.['window'] ?? null;
  const editable = useCompactLimitEditable(serverId, session);
  const anchor = useTourAnchor(tour && editable ? 'compact-limit' : null);
  return (
    <View style={styles.box}>
      <Text style={styles.text}>{compactedText(tokens, total)}</Text>
      {editable ? (
        <View ref={anchor.ref} onLayout={anchor.onLayout} collapsable={false}>
          <TextButton label={open ? m.compact_limit_close() : m.compact_limit_change_limit()} onPress={() => setOpen(!open)} />
        </View>
      ) : null}
      {editable && open ? (
        <View style={styles.panel}><CompactLimitEditor serverId={serverId!} contextK={total ? thousands(total) : null} /></View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  box: { alignItems: 'center', paddingVertical: theme.base.space[1] },
  text: { fontSize: theme.base.text.xs, color: theme.tokens.text.muted, textAlign: 'center' },
  panel: {
    alignSelf: 'stretch', padding: theme.base.space[3], borderWidth: 1, borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.md,
    backgroundColor: theme.tokens.bg.surface,
  },
}));
