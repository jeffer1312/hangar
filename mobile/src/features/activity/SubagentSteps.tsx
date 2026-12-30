import { createContext, memo, useContext, useMemo, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  currentTool, currentToolParts, extractEdits, extractFilePath, familiaTool, firstSentence, formatDuration, nomeFerramenta, parseImageMessage,
  resumoPensamento, summarizeText, summarizeToolInput, summarizeToolResult, toolCommand, toolSheetKind, toolVerbo, toolResultText, withoutExitLine,
  type ChatEvent, type SubagentStep, type ToolSheetKind,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { stepTarget } from '../../chat/agentLines';
import { EditDiff } from '../../chat/tools/EditDiff';
import { SheetBody, sheetModel } from '../../chat/tools/ToolSheetBodies';
import { Mono, OutputBlock, Prose } from '../../chat/tools/ToolSheetParts';
import { UserBubble } from '../../chat/UserBubble';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { withAlpha } from '../config/colors';
import { isNoticeLine, noticePhrase, noticeTitle } from '../notices/notices';
import { Elapsed } from './ActivityParts';
import { endClock } from './SubagentRows';

const LINE_MAX = 200;
const OUTPUT_MAX = 14;

/** A linha fechada: o começo em destaque, o alvo em mono e se há mais o que abrir. */
interface StepLine { before: string; target: string; after: string; tool: string; more: boolean }

const FILE_FAMILIES = new Set<string>(['read', 'edit', 'create']);

function toolTarget(event: ChatEvent): string {
  const name = event.tool_name ?? '';
  const input = event.tool_input ?? {};
  const { family } = currentTool(name, input);
  // O caminho e o comando inteiros: o resumo os corta no meio, antes de virarem nome de arquivo e comando enxuto.
  const whole = FILE_FAMILIES.has(family) ? extractFilePath(input) : family === 'run' && name !== 'REPL' ? toolCommand(input) : '';
  return summarizeText(stepTarget(name, whole || summarizeToolInput(name, input)), LINE_MAX);
}

function stepLine({ kind, event, phase }: Pick<SubagentStep, 'kind' | 'event' | 'phase'>, mine: boolean): StepLine {
  const text = event.text?.trim() ?? '';
  // Só código não tem frase: mostra o começo dele.
  const said = (line: string): StepLine => ({ before: line || summarizeText(text, LINE_MAX), target: '', after: '', tool: '', more: text !== line });
  if (kind === 'thought') return said(summarizeText(resumoPensamento(text), LINE_MAX));
  if (kind === 'speech') return said(firstSentence(text, LINE_MAX));
  if (kind === 'notice') return { before: isNoticeLine(event) ? noticeTitle(event) : noticePhrase(event), target: '', after: '', tool: '', more: false };
  if (kind === 'message') {
    // O cartão da tarefa só aparece com a etapa aberta.
    const attached = !!event.task_card || !!event.image_count || !!parseImageMessage(text);
    return { before: mine ? m.native_you() : m.activity_step_message(), target: '', after: summarizeText(text, LINE_MAX), tool: '', more: attached || text.length > LINE_MAX };
  }
  const name = event.tool_name ?? '';
  const target = toolTarget(event);
  const known = familiaTool(name) !== 'outra';
  if (phase === 'pending') {
    const tool = currentTool(name, event.tool_input);
    return { ...currentToolParts({ ...tool, target: known && target ? target : tool.target }), tool: nomeFerramenta(name), more: true };
  }
  const verb = phase === 'error' ? m.formato_tool_falhou() : toolVerbo(name);
  // Ferramenta sem verbo próprio já se apresenta pelo nome: não o repete embaixo.
  return { before: target ? `${verb} ` : verb, target, after: '', tool: known || phase === 'error' ? nomeFerramenta(name) : '', more: true };
}

/** Chamada sempre tem o que abrir; do texto, só ele sabe se a linha já o mostrou inteiro. */
export const stepOpens = (step: SubagentStep): boolean => step.kind === 'tool' || stepLine(step, false).more;

const ICONS: Record<SubagentStep['kind'], IconName> = { tool: 'Check', thought: 'Brain', speech: 'MessageSquare', message: 'CornerDownLeft', notice: 'Info' };

/** Uma etapa. Em `memo` com os campos soltos: o objeto da etapa nasce a cada leitura, os eventos dentro dele não. */
export const StepRow = memo(function StepRow({ id, kind, event, result, phase, open, onToggle, live, mine, sessionName, serverId }: SubagentStep & {
  open: boolean; onToggle: (id: string) => void;
  /** O subagente ainda roda: as horas contam a partir de agora. */
  live: boolean;
  /** Mensagem mandada desta tela. */
  mine: boolean; sessionName: string; serverId: string;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const line = useMemo(() => stepLine({ kind, event, phase }, mine), [kind, event, phase, mine]);
  const pending = kind === 'tool' && phase === 'pending';
  const failed = kind === 'tool' && phase === 'error';
  const accent = theme.tokens.accent.base;
  const edge = pending ? accent : failed ? theme.tokens.status.error : null;
  const icon = failed ? { color: theme.tokens.status.error, bg: theme.tokens.pill.dead.bg }
    : pending || kind === 'message' ? { color: theme.tokens.pill.working.fg, bg: theme.tokens.accent.dim }
      : kind === 'tool' ? { color: theme.tokens.status.success, bg: theme.tokens.pill.idle.bg } : { color: theme.tokens.text.muted, bg: theme.tokens.fillSubtle };
  const said = line.before + line.target + (kind === 'message' ? `: ${line.after}` : line.after);
  return (
    <View style={[styles.step, edge ? { backgroundColor: withAlpha(edge, 0.08, 'transparent') } : undefined]}>
      {edge ? <View style={[styles.strip, { backgroundColor: edge }]} /> : null}
      <Pressable onPress={line.more ? () => onToggle(id) : undefined} disabled={!line.more} accessibilityRole={line.more ? 'button' : undefined}
        accessibilityLabel={said} accessibilityState={line.more ? { expanded: open } : undefined}
        style={({ pressed }) => [styles.head, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        <View style={[styles.icon, { backgroundColor: icon.bg }]}>
          {pending ? <View style={[styles.liveDot, { backgroundColor: accent }]} /> : <Icon name={failed ? 'X' : ICONS[kind]} size={11} color={icon.color} />}
        </View>
        <View style={styles.main}>
          <Text style={[styles.line, { color: kind === 'tool' || kind === 'thought' ? theme.tokens.text.secondary : theme.tokens.text.primary }, kind === 'thought' && styles.thought]} numberOfLines={line.more ? 3 : undefined}>
            {kind === 'message' ? <Text style={[styles.verb, { color: theme.tokens.pill.working.fg }]}>{`${line.before} `}</Text> : line.before}
            {line.target ? <Text style={[styles.target, { color: theme.tokens.text.primary }]}>{line.target}</Text> : null}
            {line.after}
          </Text>
          {line.tool ? <Text style={[styles.tool, { color: theme.tokens.text.muted }]}>{line.tool}</Text> : null}
        </View>
        <StepTime ts={event.ts ?? null} pending={pending} live={live} />
        {line.more ? <View style={styles.chevron}><DisclosureChevron open={open} size={14} color={theme.tokens.text.muted} /></View> : null}
      </Pressable>
      {open && line.more ? (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(160)} style={styles.body}>
          {kind === 'tool' ? <ToolOutput event={event} result={result} phase={phase} />
            : kind === 'message' ? <UserBubble text={event.text ?? ''} sessionName={sessionName} serverId={serverId} ts={event.ts} eventId={event.id} imageCount={event.image_count ?? 0} card={event.task_card} />
              : <Box><Prose compact color={theme.tokens.text.secondary} markdown={event.text ?? ''} /></Box>}
        </Animated.View>
      ) : null}
    </View>
  );
});

function Box({ children }: { children: ReactNode }) {
  const { theme } = useUnistyles();
  return <View style={[styles.box, { backgroundColor: superficie(theme, 0.4), borderColor: theme.tokens.border.subtle }]}>{children}</View>;
}

// "há 45s" não precisa mudar a cada segundo.
const AGO_MS = 5000;
const AgoClock = createContext(0);

/** Um relógio só para o "há" de todas as etapas. */
export function StepClock({ running, children }: { running: boolean; children: ReactNode }) {
  const now = useNow(!useContext(WorkingMarkPaused) && running, AGO_MS) / 1000;
  return <AgoClock.Provider value={now}>{children}</AgoClock.Provider>;
}

function StepTime({ ts, pending, live }: { ts: number | null; pending: boolean; live: boolean }) {
  const { theme } = useUnistyles();
  const now = useContext(AgoClock);
  if (!ts) return null;
  const style = [styles.time, { color: theme.tokens.text.muted }];
  if (pending) return <Elapsed since={ts} style={style} />;
  const ago = now - ts;
  return <Text style={style}>{!live ? endClock(ts * 1000) : ago < AGO_MS / 1000 ? m.tempo_agora() : m.atividade_shell_ha({ t: formatDuration(ago) })}</Text>;
}

const NOT_LIVE = { text: null, error: null };
// O que cabe enxuto aqui; o resto tem corpo próprio na folha da conversa.
const PLAIN = new Set<ToolSheetKind>(['command', 'script', 'read']);

/** O que a chamada pediu e o que voltou. */
function ToolOutput({ event, result, phase }: Pick<SubagentStep, 'event' | 'result' | 'phase'>) {
  const { theme } = useUnistyles();
  const [full, setFull] = useState(false);
  const kind = toolSheetKind(event.tool_name);
  const edits = useMemo(() => (kind === 'edit' ? extractEdits(event.tool_name, event.tool_input) : null), [kind, event]);
  const edit = edits?.length === 1 ? edits[0] : null;
  const model = useMemo(() => (PLAIN.has(kind) || edit ? null : sheetModel(event, result, phase)), [kind, edit, event, result, phase]);
  const output = useMemo(() => withoutExitLine(toolResultText(result?.result)).trim(), [result]);
  if (model) return <SheetBody model={model} use={event} result={result} phase={phase} live={NOT_LIVE} full={full} onFull={() => setFull(true)} />;
  const input = event.tool_input ?? {};
  const command = toolCommand(input);
  const asked = edit ? '' : kind === 'script' ? command : command ? `$ ${command}` : extractFilePath(input);
  // Da edição que deu certo só interessa o diff.
  const shown = edit && phase !== 'error' ? '' : output;
  return (
    <Box>
      {asked ? <Mono accent>{asked}</Mono> : null}
      {edit ? <EditDiff oldText={edit.oldText} newText={edit.newText} /> : null}
      {shown ? <OutputBlock text={shown} full={full} onFull={() => setFull(true)} max={OUTPUT_MAX} color={phase === 'error' ? theme.tokens.status.error : undefined} />
        : edit && result ? null : <Text style={[styles.tool, { color: theme.tokens.text.muted }]}>{result ? summarizeToolResult(result, event.tool_name) : phase === 'pending' ? m.mobile_tool_sheet_running() : m.native_tool_no_result()}</Text>}
    </Box>
  );
}

const styles = StyleSheet.create((theme) => ({
  step: { borderRadius: theme.base.radius.sm, overflow: 'hidden', marginHorizontal: theme.base.space[4], marginBottom: theme.base.space[1] },
  strip: { position: 'absolute', left: 0, top: 0, bottom: 0, width: 2 },
  head: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  icon: { width: 18, height: 18, marginTop: 1, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  liveDot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  main: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  line: { ...theme.type.meta },
  thought: { fontStyle: 'italic' },
  verb: { fontWeight: theme.base.weight.medium },
  target: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs },
  tool: { fontSize: theme.base.text.xxxs },
  time: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs, lineHeight: 18, fontVariant: ['tabular-nums'] },
  chevron: { height: 18, justifyContent: 'center' },
  body: { marginLeft: theme.base.space[10], marginRight: theme.base.space[3], marginBottom: theme.base.space[2] },
  box: { borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], gap: theme.base.space[2] },
}));
