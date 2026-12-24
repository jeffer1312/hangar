import { memo, useContext, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import Animated, { FadeIn, useReducedMotion } from 'react-native-reanimated';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  clipLongLines, currentTool, currentToolParts, DETAIL_LINE_MAX_CHARS, extractEdits, extractFilePath, familiaTool, firstSentence, formatDuration, nomeFerramenta, parseImageMessage, plainMarkdown,
  resumoPensamento, rotuloDeComando, summarizeText, summarizeToolInput, summarizeToolResult, toolCommand, toolResultText, toolVerbo, withoutExitLine,
  type ChatEvent, type SubagentStep,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from '../../chat/AssistantBubble';
import { onMarkdownLinkPress } from '../../chat/openTextLink';
import { EditDiff } from '../../chat/tools/EditDiff';
import { callTarget } from '../../chat/tools/fold';
import { Mono, OutputBlock } from '../../chat/tools/ToolSheetParts';
import { UserBubble } from '../../chat/UserBubble';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { withAlpha } from '../config/colors';
import { noticePhrase } from '../notices/notices';
import { Elapsed } from './ActivityParts';

const LINE_MAX = 200;
const OUTPUT_MAX = 14;

/** Texto em markdown no tamanho desta tela, menor que o da conversa. */
export function Markdown({ children, muted = false }: { children: string; muted?: boolean }) {
  const { theme } = useUnistyles();
  const style = useMemo(() => {
    const base = mkMarkdownStyle(theme);
    const size = { fontSize: theme.base.text.sm, lineHeight: 22 };
    const color = muted ? theme.tokens.text.secondary : theme.tokens.text.primary;
    return { ...base, paragraph: { ...base.paragraph, ...size, color }, list: { ...base.list, ...size, color } };
  }, [theme, muted]);
  return <EnrichedMarkdownText markdown={clipLongLines(children, DETAIL_LINE_MAX_CHARS)} markdownStyle={style} flavor="github" onLinkPress={onMarkdownLinkPress} />;
}

/** A linha fechada: o começo em destaque, o alvo em mono e se há mais o que abrir. */
interface StepLine { before: string; target: string; after: string; tool: string; more: boolean }

function toolTarget(event: ChatEvent): string {
  const name = event.tool_name;
  const input = event.tool_input ?? {};
  const command = familiaTool(name) === 'rodou' && name !== 'REPL' ? toolCommand(input) : '';
  return command ? summarizeText(rotuloDeComando(command), LINE_MAX) : callTarget(name, summarizeToolInput(name, input));
}

function stepLine({ kind, event, phase }: SubagentStep, mine: boolean): StepLine {
  const text = event.text?.trim() ?? '';
  const said = (line: string): StepLine => ({ before: line, target: '', after: '', tool: '', more: plainMarkdown(text) !== line });
  if (kind === 'thought') return said(summarizeText(resumoPensamento(text), LINE_MAX));
  if (kind === 'speech') return said(firstSentence(text, LINE_MAX));
  if (kind === 'notice') return { before: noticePhrase(event), target: '', after: '', tool: '', more: false };
  if (kind === 'message') {
    const attached = !!event.image_count || !!parseImageMessage(text);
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

export const stepOpens = (step: SubagentStep): boolean => stepLine(step, false).more;

const ICONS: Record<SubagentStep['kind'], IconName> = { tool: 'Check', thought: 'Brain', speech: 'MessageSquare', message: 'CornerDownLeft', notice: 'Info' };

/** Uma etapa. Em `memo`: a leitura a cada poucos segundos devolve os mesmos eventos para o que não mudou. */
export const StepRow = memo(function StepRow({ step, open, onToggle, live, mine, sessionName, serverId }: {
  step: SubagentStep; open: boolean; onToggle: (id: string) => void;
  /** O subagente ainda roda: as horas contam a partir de agora. */
  live: boolean;
  /** Mensagem mandada desta tela. */
  mine: boolean; sessionName: string; serverId: string;
}) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const line = useMemo(() => stepLine(step, mine), [step, mine]);
  const { kind, phase, event } = step;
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
      <Pressable onPress={line.more ? () => onToggle(step.id) : undefined} disabled={!line.more} accessibilityRole={line.more ? 'button' : undefined}
        accessibilityLabel={said} accessibilityState={line.more ? { expanded: open } : undefined}
        style={({ pressed }) => [styles.head, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        <View style={[styles.icon, { backgroundColor: icon.bg }]}>
          {pending ? <View style={[styles.liveDot, { backgroundColor: accent }]} /> : <Icon name={failed ? 'X' : ICONS[kind]} size={11} color={icon.color} />}
        </View>
        <View style={styles.main}>
          <Text style={[styles.line, { color: kind === 'tool' || kind === 'thought' ? theme.tokens.text.secondary : theme.tokens.text.primary }, kind === 'thought' && styles.thought]} numberOfLines={3}>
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
        <Animated.View entering={reduced ? undefined : FadeIn.duration(160)} style={[styles.body, kind === 'message' ? undefined : [styles.bodyBox, { backgroundColor: superficie(theme, 0.4), borderColor: theme.tokens.border.subtle }]]}>
          {kind === 'tool' ? <ToolOutput step={step} />
            : kind === 'message' ? <UserBubble text={event.text ?? ''} sessionName={sessionName} serverId={serverId} ts={event.ts} eventId={event.id} imageCount={event.image_count ?? 0} />
              : <Markdown muted>{event.text ?? ''}</Markdown>}
        </Animated.View>
      ) : null}
    </View>
  );
});

// "há 45s" não precisa mudar a cada segundo.
const AGO_MS = 5000;

function StepTime({ ts, pending, live }: { ts: number | null; pending: boolean; live: boolean }) {
  const { theme } = useUnistyles();
  const paused = useContext(WorkingMarkPaused);
  const now = useNow(live && !pending && !paused, AGO_MS) / 1000;
  if (!ts) return null;
  const style = [styles.time, { color: theme.tokens.text.muted }];
  if (pending) return <Elapsed since={ts} style={style} />;
  if (live) return <Text style={style}>{now - ts < AGO_MS / 1000 ? m.tempo_agora() : m.atividade_shell_ha({ t: formatDuration(now - ts) })}</Text>;
  const date = new Date(ts * 1000);
  return <Text style={style}>{`${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`}</Text>;
}

/** O que a chamada pediu e o que voltou. */
function ToolOutput({ step: { event, result, phase } }: { step: SubagentStep }) {
  const { theme } = useUnistyles();
  const [full, setFull] = useState(false);
  const edits = useMemo(() => extractEdits(event.tool_name, event.tool_input), [event]);
  const output = useMemo(() => withoutExitLine(toolResultText(result?.result)).trim(), [result]);
  const input = event.tool_input ?? {};
  const script = event.tool_name === 'REPL';
  const command = toolCommand(input);
  const asked = command ? (script ? command : `$ ${command}`)
    : edits ? '' : extractFilePath(input) || (Object.keys(input).length ? JSON.stringify(input, null, 2) : '');
  // Da edição que deu certo só interessa o diff.
  const shown = edits && phase !== 'error' ? '' : output;
  return (
    <>
      {asked ? <Mono accent>{asked}</Mono> : null}
      {edits?.map((edit, i) => <EditDiff key={i} oldText={edit.oldText} newText={edit.newText} />)}
      {shown ? <OutputBlock text={shown} full={full} onFull={() => setFull(true)} max={OUTPUT_MAX} color={phase === 'error' ? theme.tokens.status.error : undefined} />
        : edits && result ? null : <Text style={[styles.tool, { color: theme.tokens.text.muted }]}>{result ? summarizeToolResult(result, event.tool_name) : phase === 'pending' ? m.mobile_tool_sheet_running() : m.native_tool_no_result()}</Text>}
    </>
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
  bodyBox: { borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], gap: theme.base.space[2] },
}));
