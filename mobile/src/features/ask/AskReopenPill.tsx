import { Pressable, Text } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { useAskColor } from '../../ui/AskFill';
import { Icon } from '../../ui/Icon';

interface Props {
  /** Quantas perguntas o pedido tem. */
  total: number;
  /** A pergunta em que a pessoa parou, a partir de 0. */
  step: number;
  onPress: () => void;
}

/**
 * A pergunta pendente com a folha fechada: a pessoa rolou a conversa para ler o contexto e volta à folha por
 * aqui, na pergunta em que parou. Parada, sem animação, por cima da conversa.
 */
export function AskReopenPill({ total, step: shown, onPress }: Props) {
  const color = useAskColor();
  const step = Math.min(shown, Math.max(total - 1, 0));
  return (
    <Pressable
      onPress={onPress}
      style={[styles.pill, { borderColor: color }]}
      accessibilityRole="button"
      accessibilityLabel={m.ask_pilula_reabrir()}
      hitSlop={6}
    >
      <Icon name="CircleHelp" size={20} color={color} />
      <Text style={styles.label}>{m.ask_pilula_pergunta()}</Text>
      {total > 1 ? <Text style={styles.count}>{`${step + 1}/${total}`}</Text> : null}
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  pill: {
    height: 40,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingLeft: theme.base.space[2],
    paddingRight: theme.base.space[3],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    backgroundColor: superficie(theme, 0.9),
  },
  label: {
    ...theme.type.label,
    color: theme.tokens.text.primary,
  },
  count: {
    ...theme.type.mono,
    color: theme.tokens.text.secondary,
  },
}));
