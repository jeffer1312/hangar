import { useEffect, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatElapsed, type ChatEvent, type CodexCommand } from '@hangar/core';
import { DisclosureChevron } from '../ui/DisclosureChevron';
import { Icon } from '../ui/Icon';
import { ORB, type OrbActivity } from '../ui/orbFrame';
import * as m from '@hangar/core/src/paraglide/messages';
import { workingLabel } from './liveWork';
import { WorkingLabel } from './WorkingLabel';

// Bloco "trabalhando" do fim da conversa (porte do fim do MessageList.svelte): linha de spinner com
// o que acontece agora, os segundos e o raciocínio chegando. Os subagentes que ainda rodam: AgentGroup.tsx.

export function CodexCommandsChip({ commands, onPress }: { commands: CodexCommand[]; onPress: () => void }) {
  const { theme } = useUnistyles();
  if (!commands.length) return null;
  const background = commands.filter(command => command.background).length;
  const label = background ? m.codex_terminals_count({ n: background }) : m.codex_commands_count({ n: commands.length });
  return <Pressable onPress={onPress} style={[styles.linha, { minHeight: 44 }]} accessibilityRole="button" accessibilityLabel={label}>
    <Icon name="Terminal" size={16} color={theme.tokens.accent.base} />
    <Text style={[styles.verbo, { color: theme.tokens.text.secondary }]}>{label}</Text>
    <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} />
  </Pressable>;
}

// Relógio só de quem mostra segundos: o tique re-renderiza a linha, não a lista.
function useAgora(): number {
  const [agora, setAgora] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setAgora(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  return agora;
}

/** O que a sessão faz agora, para a linha que o mostra. `doing` é a ferramenta em uso ("Editando app.rs"), que diz mais que
 *  o verbo do terminal; `thinking`, o raciocínio chegando; `writing`, a chamada que o modelo ainda escreve. */
export interface Work {
  label?: string | null;
  doing?: string | null;
  since: number | null;
  activity?: OrbActivity;
  thinking?: string;
  writing?: ChatEvent | null;
}

/** "Editando app.rs 12s", e o raciocínio chegando embaixo. O tempo é o do terminal; sem ele, conta do começo do turno.
 *  Com `done` (o que o trecho já fez) a linha é o cabeçalho dele, e o toque abre os passos. `open` diz que o toque
 *  expande; sem ele, leva a outro lugar. */
export function WorkingLine({ label, doing, since, activity = 'think', thinking = '', done, open, onPress }: Omit<Work, 'writing'> & {
  done?: string[]; open?: boolean; onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  const agora = useAgora();
  const lido = workingLabel(label);
  const verbo = doing ?? (thinking ? m.pensamento_vivo() : lido.text) ?? m.native_working_line();
  const tempo = lido.elapsed ?? (since !== null ? formatElapsed(Math.max(0, agora - since) / 1000) : '');
  // Os tokens cedem o lugar às contagens: as duas não cabem na largura do celular.
  const tokens = done ? null : lido.detail;
  const feito = done?.join(' · ') ?? '';
  const aria = [verbo, tempo, tokens, feito].filter(Boolean).join(', ');
  const linha = (
    <View style={styles.linha}>
      {/* Só a ação é anunciada: o relógio muda a cada segundo. */}
      <View style={styles.acao} accessibilityLiveRegion="polite" accessibilityLabel={verbo}><WorkingLabel text={verbo} activity={activity} /></View>
      {tempo ? <Text style={[styles.tempo, { color: theme.tokens.text.muted }]}>{tempo}</Text> : null}
      {tokens ? <Text style={[styles.detalhe, { color: theme.tokens.text.muted }]} numberOfLines={1}>{tokens}</Text> : null}
      {!onPress ? null : open === undefined ? <Icon name="ChevronRight" size={14} color={theme.tokens.text.muted} />
        : <DisclosureChevron open={open} size={14} color={theme.tokens.text.muted} />}
    </View>
  );
  return (
    <View style={styles.trabalho}>
      {onPress ? (
        <Pressable onPress={onPress} style={({ pressed }) => [styles.toque, pressed && { backgroundColor: theme.tokens.bg.hover }]}
          accessibilityRole="button" accessibilityLabel={aria} accessibilityState={open === undefined ? undefined : { expanded: open }}>
          {linha}
          {feito ? <Text style={[styles.feito, { color: theme.tokens.text.muted }]} numberOfLines={1}>{feito}</Text> : null}
        </Pressable>
      ) : (
        <View accessibilityRole="text" accessibilityLabel={aria}>{linha}</View>
      )}
      {/* Só a cauda: o texto inteiro a cada pedaço é trabalho à toa. */}
      {thinking ? <Text style={[styles.cauda, { color: theme.tokens.text.muted }]} numberOfLines={4}>
        {thinking.length > 280 ? '…' + thinking.slice(-280) : thinking}
      </Text> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  linha: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 32 },
  acao: { flexShrink: 1, minWidth: 0 },
  verbo: { flexShrink: 1, fontSize: theme.base.text.xs },
  tempo: { flexShrink: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  // O encolhimento pesa pelo tamanho do texto: o peso alto faz os tokens cederem antes do verbo.
  detalhe: { flexShrink: 100, minWidth: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  trabalho: { gap: theme.base.space[0.5] },
  toque: { minHeight: 44, justifyContent: 'center', borderRadius: theme.base.radius.sm },
  // As contagens e a cauda do pensamento começam na coluna do texto: depois da bolinha e do vão da linha.
  feito: { fontSize: theme.base.text.xxs, paddingLeft: ORB + theme.base.space[2] },
  cauda: { fontSize: theme.base.text.xs, fontStyle: 'italic', paddingLeft: ORB + theme.base.space[2] },
}));
