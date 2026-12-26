import { View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useAparencia } from '../stores/aparencia';

/** Cor da moldura da pergunta na conversa (Aparência › Destaque das perguntas). Mock de teste antigo pode não trazer o campo:
 *  vale o padrão, Destaque. Fica fora de `stores/aparencia` porque os testes trocam aquele módulo inteiro. */
export function useAskColor(): string {
  const { theme } = useUnistyles();
  return useAparencia((a) => a.destaquePergunta) === 'amber' ? theme.tokens.status.warning : theme.tokens.accent.base;
}

/** Fundo suave de quem espera resposta, por baixo da linha ou da aba. */
export function AskFill({ on }: { on: boolean }) {
  const { theme } = useUnistyles();
  if (!on) return null;
  return <View testID="ask-fill" pointerEvents="none" style={[styles.fill, { backgroundColor: theme.tokens.status.waiting }]} />;
}

const styles = StyleSheet.create((theme) => ({
  // Suave: o nome continua legível por cima.
  fill: { position: 'absolute', left: 0, right: 0, top: 0, bottom: 0, opacity: 0.14, borderRadius: theme.base.radius.md },
}));
