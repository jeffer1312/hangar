import { memo, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Animated, Pressable, Text, View } from 'react-native';
import Reanimated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatElapsed, subagentsAge, subagentsBackgroundLabel, subagentsCountLabel, type AgentRun, type ChatEvent, type CodexCommand } from '@hangar/core';
import { WorkingMark, WorkingMarkPaused } from '../ui/WorkingMark';
import { Icon } from '../ui/Icon';
import { BotMark } from '../ui/BotMark';
import { ShimmerText } from '../ui/ShimmerText';
import { useNow } from '../ui/useNow';
import { superficie } from '../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';
import { workingLabel } from './liveWork';
import { agentIdentities, agentModel, matchAgentSubagent } from '../features/activity/agentModel';
import { useAgentSubagents, type AgentSubagents } from '../features/activity/useAgentSubagents';

// Bloco "trabalhando" do fim da conversa (porte do fim do MessageList.svelte): linha de spinner com
// o verbo do terminal e os segundos, o raciocínio chegando e os subagentes que ainda rodam.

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

function Pulso({ children }: { children: ReactNode }) {
  const op = useRef(new Animated.Value(1)).current;
  useEffect(() => {
    const l = Animated.loop(Animated.sequence([
      Animated.timing(op, { toValue: 0.4, duration: 900, useNativeDriver: true }),
      Animated.timing(op, { toValue: 1, duration: 900, useNativeDriver: true }),
    ]));
    l.start();
    return () => l.stop();
  }, [op]);
  return <Animated.View style={{ opacity: op }}>{children}</Animated.View>;
}

/** "Pensando… 12s": texto e tempo do rótulo do terminal; sem tempo nele, conta do começo do turno. */
export function WorkingLine({ label, since }: { label?: string | null; since: number | null }) {
  const { theme } = useUnistyles();
  const agora = useAgora();
  const lido = workingLabel(label);
  const verbo = lido.text ?? m.native_working_line();
  const tempo = lido.elapsed ?? (since !== null ? formatElapsed(Math.max(0, agora - since) / 1000) : '');
  return (
    <View style={styles.linha} accessibilityRole="text" accessibilityLiveRegion="polite"
      accessibilityLabel={[verbo, tempo, lido.detail].filter(Boolean).join(', ')}>
      <WorkingMark size={16} color={theme.tokens.accent.base} />
      <Text style={[styles.verbo, { color: theme.tokens.text.secondary }]} numberOfLines={1}>{verbo}</Text>
      {tempo ? <Text style={[styles.tempo, { color: theme.tokens.text.muted }]}>{tempo}</Text> : null}
      {/* Os tokens cedem a linha antes do verbo e do tempo. */}
      {lido.detail ? <Text style={[styles.detalhe, { color: theme.tokens.text.muted }]} numberOfLines={1}>{lido.detail}</Text> : null}
    </View>
  );
}

/** Raciocínio chegando (Claude sem terminal). Some quando o bloco cai no transcript, então o tempo
 *  conta da montagem. Só a cauda: o texto inteiro a cada pedaço é trabalho à toa. */
export function PensamentoVivo({ texto }: { texto: string }) {
  const { theme } = useUnistyles();
  const inicio = useRef(Date.now()).current;
  const agora = useAgora();
  const cauda = texto.length > 280 ? '…' + texto.slice(-280) : texto;
  return (
    <View style={styles.pensamento} accessibilityLiveRegion="none">
      <View style={styles.linha}>
        <Pulso><Icon name="Brain" size={THOUGHT_ICON} color={theme.tokens.accent.base} /></Pulso>
        <Text style={[styles.verbo, { color: theme.tokens.text.secondary }]}>{m.pensamento_vivo()}</Text>
        <Text style={[styles.tempo, { color: theme.tokens.text.muted }]}>
          {formatElapsed(Math.max(0, agora - inicio) / 1000)}
        </Text>
      </View>
      <Text style={[styles.cauda, { color: theme.tokens.text.muted }]} numberOfLines={4}>{cauda}</Text>
    </View>
  );
}

/** Subagentes ainda rodando, grudados no fim até acabarem de verdade: um Agent em background
 *  devolve resultado na hora e o cartão dele subia com a conversa, com a sessão parecendo parada. */
export const AgentesRodando = memo(function AgentesRodando({ agentes, inicio, onAbrir, serverId, sessionName, events = EMPTY_EVENTS, eventsRevision, subagentSnapshot }: {
  agentes: AgentRun[];
  inicio: (id: string) => number | null;
  onAbrir?: () => void;
  serverId?: string;
  sessionName?: string;
  events?: ChatEvent[];
  eventsRevision?: number;
  subagentSnapshot?: AgentSubagents;
}) {
  const { theme } = useUnistyles();
  const agora = useAgora();
  const conversation = events.find(event => event.kind !== 'notice' && !event.id.startsWith('queued-'))?.id;
  const localSubagents = useAgentSubagents(serverId, sessionName, subagentSnapshot === undefined && agentes.length > 0, conversation,
    agentes.some(agent => !!agent.agentPath));
  const { subs, error, retry } = subagentSnapshot ?? localSubagents;
  const ids = useMemo(() => agentIdentities(events), [events, eventsRevision]);
  return (
    // Sem região viva: o rótulo de cada agente leva o relógio, e o leitor de tela anunciaria a cada segundo.
    <View style={styles.agentes}>
      {agentes.map((a) => {
        const model = agentModel(a, matchAgentSubagent(subs, a, ids));
        const t0 = inicio(a.id);
        const tempo = a.waiting ? m.tool_agente_esperando() : t0 !== null ? m.tool_executando_ha({ tempo: formatElapsed(Math.max(0, agora - t0) / 1000) }) : m.estado_em_execucao();
        return <AgentCard key={a.id} description={a.description} tag={a.subagentType} model={model} tempo={tempo} waiting={!!a.waiting} onPress={onAbrir} />;
      })}
      {error ? <View>
        <Text style={[styles.model, { color: theme.tokens.status.warning }]} accessibilityRole="alert">{error}</Text>
        <Pressable onPress={retry} style={styles.retry} accessibilityRole="button">
          <Text style={[styles.model, { color: theme.tokens.accent.base }]}>{m.sync_retry()}</Text>
        </Pressable>
      </View> : null}
    </View>
  );
});

/** Subagentes rodando, em cima dos cartões deles: com a sessão parada diz que seguem em segundo plano e
 *  corre uma linha na base, porque a sessão parece pronta; trabalhando, fica curto e sem a linha. */
export const SubagentsBar = memo(function SubagentsBar({ count, since, working, onPress }: {
  count: number; since: number | null; working: boolean; onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  const now = useNow(since !== null);
  const accent = theme.tokens.accent.base;
  const label = working ? subagentsCountLabel(count) : subagentsBackgroundLabel(count);
  const age = subagentsAge(since, now);
  return (
    <View style={styles.subagents}>
      <Pressable
        onPress={onPress}
        disabled={!onPress}
        hitSlop={SUBAGENTS_HIT_SLOP}
        style={({ pressed }) => [styles.subagentsButton, { backgroundColor: theme.tokens.accent.dim }, pressed && { backgroundColor: theme.tokens.bg.hover }]}
        accessibilityRole={onPress ? 'button' : undefined}
        accessibilityLabel={[label, age].filter(Boolean).join(', ')}
        accessibilityHint={onPress ? m.subagents_open_hint() : undefined}
      >
        <BotMark size={14} color={accent} />
        <Text style={[styles.subagentsLabel, { color: accent }]} numberOfLines={1}>{label}</Text>
        {age ? <Text style={[styles.subagentsAge, { color: theme.tokens.text.muted }]}>{age}</Text> : null}
        {onPress ? <Icon name="ChevronRight" size={12} color={accent} /> : null}
      </Pressable>
      {working ? null : <RunningLine color={accent} track={theme.tokens.accent.dim} />}
    </View>
  );
});

// Linha fina indeterminada: um brilho atravessa a base de tempos em tempos; parada com movimento reduzido.
// As pontas do brilho são a própria cor sem alfa: `transparent` puxa para o preto no meio do degradê do iOS.
function RunningLine({ color, track }: { color: string; track: string }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const [width, setWidth] = useState(0);
  const running = !reduced && !paused && width > 0;
  const x = useSharedValue(0);
  useEffect(() => {
    if (!running) {
      cancelAnimation(x);
      x.value = 0;
      return;
    }
    x.value = 0;
    x.value = withRepeat(withTiming(1, { duration: 2400, easing: Easing.inOut(Easing.quad) }), -1, false);
    return () => cancelAnimation(x);
  }, [running, x]);
  const glow = width * 0.3;
  const slide = useAnimatedStyle(() => ({ transform: [{ translateX: -glow + x.value * (width + glow) }] }));
  return (
    <View testID="subagents-running-line" style={[styles.runningLine, { backgroundColor: track }]} pointerEvents="none"
      onLayout={(e) => setWidth(e.nativeEvent.layout.width)}>
      {running ? (
        <Reanimated.View style={[styles.runningGlow, { width: glow }, slide]}>
          <LinearGradient colors={[`${color}00`, color, `${color}00`]} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={styles.fill} />
        </Reanimated.View>
      ) : null}
    </View>
  );
}

/** Cartão de um subagente rodando, sem estado: a conversa e a animação da novidade desenham com ele. */
export function AgentCard({ description, tag, model, tempo, waiting = false, onPress }: {
  description?: string | null; tag?: string | null; model?: string | null; tempo: string; waiting?: boolean; onPress?: () => void;
}) {
  const { theme } = useUnistyles();
  return (
    <Pressable
      onPress={onPress}
      disabled={!onPress}
      style={({ pressed }) => [styles.agente, { borderColor: theme.tokens.border.subtle }, pressed && { backgroundColor: theme.tokens.bg.hover }]}
      accessibilityRole={onPress ? 'button' : undefined}
      accessibilityLabel={[description, tag, model, tempo].filter(Boolean).join(', ')}
      accessibilityHint={onPress ? m.tool_abrir_agente() : undefined}
    >
      {waiting ? <Icon name="Hourglass" size={16} color={theme.tokens.text.muted} /> : <ActivityIndicator size="small" color={theme.tokens.accent.base} />}
      <View style={styles.agenteCorpo}>
        <View style={styles.agenteCab}>
          {/* Rodando, o brilho passa pelas letras; esperando o próprio trabalho de fundo, texto normal. */}
          <ShimmerText text={description || m.atividade_subagente()} style={styles.agenteDesc}
            color={theme.tokens.text.muted} litColor={theme.tokens.text.primary} active={!waiting} />
          {tag ? (
            <Text style={[styles.tag, { color: theme.tokens.text.secondary, backgroundColor: superficie(theme, 0.8) }]} numberOfLines={1}>
              {tag}
            </Text>
          ) : null}
        </View>
        {model ? <Text style={[styles.model, { color: theme.tokens.text.muted }]} numberOfLines={1}>{model}</Text> : null}
        <Text style={[styles.tempo, { color: waiting ? theme.tokens.text.muted : theme.tokens.accent.base }]} numberOfLines={1}>{tempo}</Text>
      </View>
      {onPress ? <Icon name="ChevronRight" size={16} color={theme.tokens.text.muted} /> : null}
    </Pressable>
  );
}

const EMPTY_EVENTS: ChatEvent[] = [];
// O botão mede uns 26 pt: a folga completa os 44 do toque.
const SUBAGENTS_HIT_SLOP = { top: 9, bottom: 9 };
// A cauda do pensamento começa na coluna do texto: depois do ícone e do vão da linha.
const THOUGHT_ICON = 15;

const styles = StyleSheet.create((theme) => ({
  linha: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 32 },
  verbo: { flexShrink: 1, fontSize: theme.base.text.xs },
  tempo: { flexShrink: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  // O encolhimento pesa pelo tamanho do texto: o peso alto faz os tokens cederem antes do verbo.
  detalhe: { flexShrink: 100, minWidth: 0, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  pensamento: { gap: theme.base.space[0.5] },
  cauda: { fontSize: theme.base.text.xs, fontStyle: 'italic', paddingLeft: THOUGHT_ICON + theme.base.space[2] },
  agentes: { gap: theme.base.space[1] },
  agente: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    minHeight: 44,
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
  },
  agenteCorpo: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  agenteCab: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minWidth: 0 },
  agenteDesc: { flexShrink: 1, fontSize: theme.base.text.sm },
  model: { ...theme.type.caption, fontFamily: theme.base.fontMono },
  retry: { minHeight: 44, minWidth: 44, justifyContent: 'center', alignSelf: 'flex-start' },
  tag: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs, paddingHorizontal: theme.base.space[1.5], paddingVertical: 1, borderRadius: theme.base.radius.full, overflow: 'hidden' },
  subagents: { gap: theme.base.space[1.5], paddingVertical: theme.base.space[1] },
  subagentsButton: {
    flexDirection: 'row', alignItems: 'center', alignSelf: 'flex-start', gap: theme.base.space[1.5], maxWidth: '100%',
    minHeight: 26, paddingHorizontal: theme.base.space[2], borderRadius: theme.base.radius.sm,
  },
  subagentsLabel: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  subagentsAge: { flexShrink: 0, fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  runningLine: { height: 2, borderRadius: 1, overflow: 'hidden' },
  runningGlow: { position: 'absolute', top: 0, bottom: 0, left: 0 },
  fill: { flex: 1 },
}));
