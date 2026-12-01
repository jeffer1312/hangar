import { View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useAparencia } from '../stores/aparencia';

/** Cor de quem espera resposta (Aparência › Destaque das perguntas). Mock de teste antigo pode não trazer o campo:
 *  vale o padrão, Destaque. Fica fora de `stores/aparencia` porque os testes trocam aquele módulo inteiro. */
export function useAskColor(): string {
  const { theme } = useUnistyles();
  return useAparencia((a) => a.destaquePergunta) === 'amber' ? theme.tokens.status.warning : theme.tokens.accent.base;
}

/** Fundo suave de quem espera resposta, por baixo da linha ou da aba. */
export function AskFill({ on }: { on: boolean }) {
  const color = useAskColor();
  if (!on) return null;
  return <View testID="ask-fill" pointerEvents="none" style={[styles.fill, { backgroundColor: color }]} />;
}

const styles = StyleSheet.create((theme) => ({
  // Suave: o nome continua legível por cima.
  fill: { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0, opacity: 0.14, borderRadius: theme.base.radius.md },
}));
