import { Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import type { Server } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { Button, usePalette } from './AssistantPageParts';
import { lookUndoKey, undoLook, useLookUndos } from './lookChange';
import * as m from '@hangar/core/src/paraglide/messages';

/** "Mudou a aparência", com o Desfazer: embaixo da resposta na conversa e do balão nas peças. `current`: o Desfazer da aparência de agora. */
export function LookChangeNote({ server, undo, current }: { server: Server; undo: string; current: string | null }) {
  const p = usePalette();
  const state = useLookUndos((s) => s[lookUndoKey(server.id, undo)]);
  const offered = undo === current;
  // Sem resposta e com a aparência já em outro Desfazer: o pedido valeu.
  const done = state === 'done' || (typeof state === 'object' && state.lost && !offered);
  const error = done ? '' : state === 'refused' ? m.assistant_look_err_undo_missing() : typeof state === 'object' ? state.error : '';
  return <View style={[styles.note, { backgroundColor: p.s1, borderColor: p.line2 }]}>
    <View style={styles.row}>
      <Icon name="Palette" size={16} color={p.sub} />
      <Text style={[styles.title, { color: p.ink }]}>{m.assistant_look_changed()}</Text>
      {state === 'refused' && !offered ? null : <Button label={done ? m.assistant_look_undone() : m.comum_desfazer()} a11yLabel={done ? undefined : m.assistant_look_undo_label()} busy={state === 'busy'} disabled={done}
        onPress={() => undoLook(server, undo)} />}
    </View>
    {error ? <Text selectable accessibilityRole="alert" style={[styles.error, { color: p.danger }]}>{error}</Text> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  note: { alignSelf: 'flex-start', maxWidth: '100%', gap: theme.base.space[1.5], marginTop: theme.base.space[2], paddingVertical: theme.base.space[1.5], paddingLeft: theme.base.space[3],
    paddingRight: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.lg },
  // Ao lado do personagem falta largura: o botão desce em vez de cortar o texto.
  row: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  title: { flexShrink: 1, fontSize: theme.base.text.xs },
  error: { fontSize: theme.base.text.xs },
}));
