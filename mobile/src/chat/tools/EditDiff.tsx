import { useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { clipDiff, computeEditDiff } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// Cada linha do diff é um <Text> próprio, sem virtualização: um Write de arquivo inteiro monta
// milhares de views de uma vez. Mostra o começo e deixa o resto atrás de um toque.
const TETO = 300;

// Diff do Edit/Write sobre o computeEditDiff do core (a mesma conta da PWA). Sem flag de
// truncamento: acima do teto de Myers o core já devolve del+add em bloco.
export function EditDiff({ oldText, newText }: { oldText: string; newText: string }) {
  const { theme } = useUnistyles();
  const [tudo, setTudo] = useState(false);
  // Myers sobre arquivo inteiro não pode rodar de novo a cada render do tema.
  const d = useMemo(() => clipDiff(computeEditDiff(oldText, newText)), [oldText, newText]);
  const bg = (op: 'ctx' | 'del' | 'add') => op === 'add' ? theme.tokens.status.success + '2e' : op === 'del' ? theme.tokens.status.error + '2e' : 'transparent';
  const total = d.ops.length;
  const corte = tudo ? total : Math.min(TETO, total);
  const maisLinhas = corte < total ? (
    <Pressable onPress={() => setTudo(true)} style={styles.mais} accessibilityRole="button">
      <Text style={[styles.maisTxt, { color: theme.tokens.accent.base }]}>{m.tool_mostrar_mais_linhas({ n: total - corte })}</Text>
    </Pressable>
  ) : null;
  return (
    <View>
      {d.ops.slice(0, corte).map((l, i) => (
        <Text key={i} style={[styles.line, { backgroundColor: bg(l.op), color: theme.tokens.text.primary }]}>
          {l.op === 'add' ? '+' : l.op === 'del' ? '−' : ' '} {l.text}
        </Text>
      ))}
      {maisLinhas}
      <Text style={[styles.line, { color: theme.tokens.text.muted }]}>+{d.add} −{d.del}</Text>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  line: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[1.5], paddingVertical: 1 },
  mais: { paddingVertical: theme.base.space[2], paddingHorizontal: theme.base.space[1.5], minHeight: 44, justifyContent: 'center' },
  maisTxt: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
}));
