import { StyleSheet } from 'react-native-unistyles';

// Faixas da lista por máquina (chaveiro, login vencendo): mesmo visual, sem puxar o que cada uma faz.
export const noticeStyles = StyleSheet.create((theme) => ({
  box: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], gap: theme.base.space[2] },
  head: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  headText: { flex: 1, gap: theme.base.space[0.5] },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  hint: { fontSize: theme.base.text.xs },
  field: { flexDirection: 'row', alignItems: 'center', borderWidth: 1, borderRadius: theme.base.radius.lg },
  input: { flex: 1, minHeight: 44, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.base },
  reveal: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center' },
  button: { minHeight: 44, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  buttonText: { color: theme.ink.onAccent, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
