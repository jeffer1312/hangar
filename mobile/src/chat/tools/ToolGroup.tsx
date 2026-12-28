import { memo, useCallback, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ChatEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { WorkingMark } from '../../ui/WorkingMark';
import { ToolCard } from './ToolCard';
import { TerminalToolGroup } from './TerminalToolGroup';
import { DesktopToolGroup } from './DesktopToolGroup';
import { LINES_SHOWN, MoreLines } from './MoreLines';
import { WorkRun } from './WorkRun';
import { ThinkingBlock } from '../ThinkingBlock';
import { WorkingLine, type Work } from '../LiveWork';
import { PauseOffScreen } from '../../ui/onScreen';
import { appendFoldSummary, callsLabel, doneSoFar, failedLabel, memoriesLabel, summaryTitle, type FoldSummary } from './fold';
import type { Ferramentas } from '../../stores/aparencia';

// Grupo pequeno nasce aberto nos Chips, como no Rust (CHIPS_OPEN_UP_TO).
const CHIPS_ABERTO_ATE = 5;

// Trecho de trabalho dobrado numa linha: "› Pensou 3× · 2 comandos · 1 falhou".
// Aberto, as linhas ficam num fio vertical à esquerda (nos Chips, numa tabela com borda). Fechado,
// a marca de trabalho no cabeçalho diz que algo roda, como no nativo: uma linha por chamada em voo
// surgia e sumia a cada comando (no Code Mode, a cada chamada do script) e fazia a conversa pular.
// Trecho de uma linha só não ganha cabeçalho: dobrar uma linha numa linha não resume nada.
// Com `work` (o trecho do fim da conversa, com a sessão trabalhando) o cabeçalho é a linha ao vivo: uma linha só diz o que
// acontece, e ao terminar ela volta a ser o resumo, no mesmo lugar.
export const ToolGroup = memo(function ToolGroup({
  parts,
  summary,
  resultOf,
  onAbrir,
  onExpand,
  look = 'tree',
  pluginServers,
  work,
}: {
  parts: ChatEvent[];
  summary?: FoldSummary;
  resultOf: (t: ChatEvent) => ChatEvent | null;
  onAbrir: (use: ChatEvent) => void;
  onExpand?: () => void;
  look?: Ferramentas;
  pluginServers?: readonly string[];
  work?: Work;
}) {
  const { theme } = useUnistyles();
  const folded = summary ?? appendFoldSummary(undefined, parts, resultOf);
  const linhas = folded.lines;
  const calls = folded.calls;
  // Trecho que veio resumido do servidor: só a linha de resumo, em qualquer estilo, até a pessoa abrir.
  const { summarized } = folded;
  const chips = look === 'chips' && !summarized;
  const [virado, setVirado] = useState(false);
  const aberto = (chips && calls <= CHIPS_ABERTO_ATE) !== virado;
  const [tudo, setTudo] = useState(false);
  const falhas = failedLabel(folded.failures);
  const memorias = memoriesLabel(folded.memories);
  // No Claude Desktop só pensamento e Agent passam por aqui (as chamadas viram a linha de resumo),
  // e os dois se desenham como na Árvore.
  const cardLook: Ferramentas = look === 'claudeDesktop' ? 'tree' : look;
  // Estável entre renders: o DesktopToolGroup a recebe como prop e fica em `memo`.
  const linha = useCallback((p: ChatEvent) =>
    p.kind === 'work'
      ? <WorkRun key={p.id} summary={p} look={cardLook} onOpen={onAbrir} onExpand={onExpand} />
      : p.kind === 'thinking'
      ? <ThinkingBlock key={p.id} ev={p} />
      : <ToolCard key={p.id} use={p} result={resultOf(p)} onPress={onAbrir} look={cardLook} />, [resultOf, onAbrir, onExpand, cardLook]);

  if (look === 'terminal' && !summarized) return <TerminalToolGroup parts={parts} resultOf={resultOf} onExpand={onExpand} onOpen={onAbrir} pluginServers={pluginServers} />;
  if (look === 'claudeDesktop' && !summarized) return <DesktopToolGroup parts={parts} resultOf={resultOf} onExpand={onExpand} onOpen={onAbrir} renderOther={linha} />;
  // Tabela dos Chips: caixa com borda e divisória entre as linhas (chip_table do Rust).
  const tabela = (ls: ChatEvent[]) => (
    <View style={[styles.tabela, { borderColor: theme.tokens.border.subtle }]}>
      {ls.map((p, i) => (
        <View key={p.id} style={i > 0 ? { borderTopWidth: 1, borderTopColor: theme.tokens.border.subtle } : undefined}>{linha(p)}</View>
      ))}
    </View>
  );

  if (linhas.length === 0 && !work) return null;
  if (linhas.length === 1 && !work && !summarized) return chips && linhas[0].kind === 'tool_use' ? tabela(linhas) : linha(linhas[0]);

  const titulo = summaryTitle(folded);
  const chamadas = chips && calls ? ` · ${callsLabel(calls)}` : '';
  const visiveis = aberto ? (tudo ? linhas : linhas.slice(0, LINES_SHOWN)) : [];
  const virar = () => {
    if (!aberto) onExpand?.();
    setVirado((v) => !v);
  };
  return (
    <View style={[styles.wrap, !work && !aberto && styles.compact]}>
      {work ? <PauseOffScreen><WorkingLine {...work} done={doneSoFar(folded)} open={aberto} onPress={virar} /></PauseOffScreen> : <Pressable
        onPress={virar}
        hitSlop={aberto ? 6 : undefined}
        style={({ pressed }) => [styles.head, !aberto && styles.collapsed, pressed && { backgroundColor: theme.tokens.bg.hover }]}
        accessibilityRole="button"
        accessibilityLabel={[titulo + chamadas, memorias, falhas].filter(Boolean).join(', ')}
        accessibilityState={{ expanded: aberto }}
      >
        <Icon name={aberto ? 'ChevronDown' : 'ChevronRight'} size={14} color={theme.tokens.text.muted} />
        <Text style={styles.titulo} numberOfLines={1}>
          <Text style={{ color: chips ? theme.tokens.text.primary : theme.tokens.text.muted }}>{titulo}</Text>
          {chamadas ? <Text style={{ color: theme.tokens.text.muted }}>{chamadas}</Text> : null}
          {memorias ? <Text style={{ color: theme.tokens.accent.base }}>{` · ${memorias}`}</Text> : null}
          {falhas ? <Text style={{ color: theme.tokens.status.warning }}>{` · ${falhas}`}</Text> : null}
        </Text>
        {folded.live.size ? <WorkingMark size={12} color={theme.tokens.accent.base} /> : null}
      </Pressable>}
      {aberto ? (
        <View style={chips ? undefined : [styles.fio, { borderLeftColor: theme.tokens.border.default }]}>
          {chips ? tabela(visiveis) : visiveis.map(linha)}
          {work?.writing ? <ToolCard use={work.writing} result={null} onPress={onAbrir} look={cardLook} escrevendo /> : null}
          {!tudo && linhas.length > LINES_SHOWN ? <MoreLines label={m.tool_mostrar_todas({ n: linhas.length })} onPress={() => { onExpand?.(); setTudo(true); }} /> : null}
        </View>
      ) : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  wrap: { gap: theme.base.space[0.5] },
  head: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    minHeight: 32,
    marginLeft: -theme.base.space[1],
    paddingRight: theme.base.space[1],
    borderRadius: theme.base.radius.sm,
  },
  // A área de toque aproveita o vão entre itens sem afastar o resumo da resposta.
  compact: { marginBottom: -theme.base.space[2] },
  collapsed: { minHeight: 44, paddingTop: theme.base.space[3] },
  titulo: { flex: 1, minWidth: 0, ...theme.type.meta },
  // Fio à esquerda em vez de caixa: o trabalho é aparte da conversa, não um cartão — superfície
  // própria aqui viraria retângulo chapado por cima do papel de parede.
  fio: { marginLeft: theme.base.space[2], paddingLeft: theme.base.space[2], borderLeftWidth: 1 },
  // Os Chips são a exceção pedida: tabela só com borda, sem fundo, para seguir o papel de parede.
  tabela: { borderWidth: 1, borderRadius: theme.base.radius.sm, overflow: 'hidden' },
}));
