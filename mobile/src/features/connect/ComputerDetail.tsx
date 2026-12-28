import { View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import * as m from '@hangar/core/src/paraglide/messages';

/** O menu de um computador, só com dados: a folha e a miniatura da novidade desenham o mesmo. */
export function ComputerDetail({ next, busy, removeDisabled, onLeave, onRemove }: {
  /** A ação que cabe agora (adicionar, tentar de novo), com o motivo quando algo falhou. */
  next: { title: string; reason?: string; onPress: () => void } | null;
  /** Remover da conta em andamento. */
  busy: boolean;
  removeDisabled: boolean;
  /** Tirar só deste app; ausente quando ele já está fora. */
  onLeave?: () => void;
  onRemove: () => void;
}) {
  return <>
    <Notice text={next?.reason ?? ''} error />
    <View style={styles.actions}>
      {next ? <Pill label={next.title} disabled={busy} onPress={next.onPress} /> : null}
      {onLeave ? <Pill label={m.connect_remove_from_app()} disabled={busy} onPress={onLeave} /> : null}
      <Pill danger label={busy ? m.connect_computer_removing() : m.connect_computer_remove()} disabled={removeDisabled} onPress={onRemove} />
    </View>
  </>;
}

const styles = StyleSheet.create((theme) => ({
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
}));
