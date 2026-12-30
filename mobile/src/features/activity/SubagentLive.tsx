import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { LegendList } from '@legendapp/list/react-native';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  codexSubagentState, formatDuration, formatElapsed, getSubagent, mensagemDeErro, nomeFerramenta, plainMarkdown, prependOlder, projectCodexSubagent, sameEvent,
  sendSubagentMessage, subagentSteps,
} from '@hangar/core';
import type { ChatEvent, CodexSubagents, Server, SubagentRun, SubagentStep } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { callsLabel } from '../../chat/tools/fold';
import { Prose } from '../../chat/tools/ToolSheetParts';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';
import { superficie } from '../../theme/superficie';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { PauseOffScreen, ScrollWatch, useScrollWatch } from '../../ui/onScreen';
import { Tap } from '../assistant/AssistantPageParts';
import { withAlpha } from '../config/colors';
import { ActionText, Elapsed, LiveOrb, OutcomeIcon, outcomeColors, Section } from './ActivityParts';
import { ActivityTimeout, useActivityRequest } from './useActivityRequest';
import { endOrLastNews, knownCalls, lastNews, outcomeOf, subagentStatus, type SubagentStatus } from './agentModel';
import { endClock, liveAction } from './SubagentRows';
import { StepClock, StepRow, stepOpens } from './SubagentSteps';

export { subagentStatus };

interface Props {
  server: Server;
  sessionName: string;
  agentId: string;
  // O que o transcript do PAI diz (Claude): true/false, ou null quando só o disco conhece o subagente.
  paiRodando?: boolean | null;
  states?: CodexSubagents;
  /** Conversa que só se acompanha: sem o campo de mensagem. */
  readOnly?: boolean;
}

export function subagentProblemText(code: string): string {
  switch (code) {
    case 'erro_subagente_estado_indisponivel': return m.erro_subagente_estado_indisponivel();
    case 'erro_subagente_mensagem_sem_resposta': return m.erro_subagente_mensagem_sem_resposta();
    case 'erro_subagente_mensagem_sem_plugin': return m.erro_subagente_mensagem_sem_plugin();
    case 'erro_subagente_mensagem_plugin_antigo': return m.erro_subagente_mensagem_plugin_antigo();
    case 'erro_subagente_mensagem_sem_terminal': return m.erro_subagente_mensagem_sem_terminal();
    case 'erro_subagente_mensagem_vinculo_desatualizado': return m.erro_subagente_mensagem_vinculo_desatualizado();
    default: return mensagemDeErro(code) ?? code;
  }
}

/** A leitura nova com os objetos antigos no que não mudou: as etapas prontas não se redesenham a cada consulta. */
function keepEvents(before: ChatEvent[] | undefined, next: ChatEvent[]): ChatEvent[] {
  if (!before?.length || !next.length) return next;
  const joined = prependOlder(before, next) ?? next;
  const known = new Map(before.map((event) => [event.id, event]));
  const kept = joined.map((event) => { const old = known.get(event.id); return old && sameEvent(old, event) ? old : event; });
  return kept.length === before.length && kept.every((event, i) => event === before[i]) ? before : kept;
}

/** Em `memo`: a conversa de quem o abriu segue recebendo eventos por trás, e nenhum deles muda isto. */
export const SubagentLive = memo(function SubagentLive(props: Props) {
  return <SubagentConversation key={JSON.stringify([props.server.id, props.sessionName, props.agentId])} {...props} />;
});

function SubagentConversation({ server, sessionName, agentId, paiRodando = null, states, readOnly = false }: Props) {
  const { theme } = useUnistyles();
  const readActivity = useActivityRequest();
  const [rawDetail, setDetail] = useState<SubagentRun | null>(null);
  const detail = rawDetail ? projectCodexSubagent(rawDetail, states) : null;
  const nativeState = codexSubagentState(states, agentId, detail?.agentPath);
  const lifecycle = JSON.stringify([nativeState?.state, nativeState?.ended_at]);
  const latestStates = useRef(states);
  latestStates.current = states;
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const [limit, setLimit] = useState(200);
  // Pelo que a leitura trouxe: a lista guarda também o que já saiu da janela do servidor.
  const [older, setOlder] = useState(false);
  const [sent, setSent] = useState<ReadonlySet<string>>(NOTHING);
  const [filter, setFilter] = useState<string | null>(null);
  const [opened, setOpened] = useState<ReadonlySet<string>>(NOTHING);
  const scrollWatch = useScrollWatch();

  useEffect(() => {
    setLoading(true);
    setError('');
    let active = true;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let stopped = false;
    let gen = 0;
    let failCount = 0;

    async function tick() {
      const myGen = ++gen;
      try {
        const d = await readActivity(() => getSubagent(sessionName, agentId, limit, server));
        if (!active || myGen !== gen) return;
        if (!d.ilegivel && d.events === undefined) {
          setDetail(previous => ({ ...d, events: previous?.events }));
          setError(m.atividade_erro_transcript());
          setLoading(false);
          stopped = true;
          return;
        }
        setDetail(previous => ({ ...d, events: d.events && keepEvents(previous?.events, d.events) }));
        setOlder((d.events?.length ?? 0) >= limit);
        setError('');
        failCount = 0;
        setLoading(false);
        const status = subagentStatus(projectCodexSubagent(d, latestStates.current), paiRodando, Date.now());
        stopped = status === 'finished' || status === 'failed'
          || codexSubagentState(latestStates.current, agentId, d.agentPath)?.state === null;
      } catch (e) {
        if (!active || myGen !== gen) return;
        failCount += 1;
        if (e instanceof ActivityTimeout || (e && typeof e === 'object' && 'status' in e && e.status === 404) || failCount >= 3) {
          stopped = true;
          setError(e instanceof ActivityTimeout ? e.message : m.atividade_erro_vivo());
          setLoading(false);
        }
      }
    }

    // Espera a leitura anterior para não empilhar pedidos em servidor lento.
    async function loop() {
      await tick();
      if (active && !stopped) timer = setTimeout(loop, 2500);
    }

    void loop();
    return () => {
      active = false;
      if (timer) clearTimeout(timer);
    };
  }, [server, sessionName, agentId, paiRodando, lifecycle, retry, limit, readActivity]);

  const status = detail ? subagentStatus(detail, paiRodando, Date.now()) : null;
  const running = status === 'running';
  const ended = status === 'finished' || status === 'failed' ? status : null;
  const events = detail?.events;
  const prompt = detail?.prompt ?? null;
  const { steps, reply } = useMemo(() => subagentSteps(events ?? [], { prompt, ended }), [events, prompt, ended]);
  const shown = useMemo(() => (filter ? steps.filter(step => step.event.tool_name === filter) : steps), [steps, filter]);
  const toggle = useCallback((id: string) => setOpened(before => {
    const next = new Set(before);
    if (!next.delete(id)) next.add(id);
    return next;
  }), []);
  const renderStep = useCallback(({ item }: { item: SubagentStep }) => (
    <StepRow {...item} open={opened.has(item.id)} onToggle={toggle} live={running} mine={item.kind === 'message' && sent.has(item.event.text?.trim() ?? '')}
      sessionName={sessionName} serverId={server.id} />
  ), [opened, toggle, running, sent, sessionName, server.id]);

  const openable = useMemo(() => shown.filter(stepOpens), [shown]);

  const errorNotice = error ? (
    <View style={styles.notice}>
      <Text style={[styles.err, { color: theme.tokens.status.error }]} accessibilityRole="alert">{error}</Text>
      <Pressable style={styles.retry} accessibilityRole="button" onPress={() => setRetry(value => value + 1)}>
        <Text style={[styles.muted, { color: theme.tokens.accent.base }]}>{m.sync_retry()}</Text>
      </Pressable>
    </View>
  ) : null;

  if (loading && !detail) {
    return (
      <View style={styles.center}>
        <ActivityIndicator color={theme.tokens.text.muted} />
        <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{m.comum_carregando()}</Text>
      </View>
    );
  }

  if (!detail || !status) {
    return <View style={styles.center}>{errorNotice ?? <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{m.atividade_sem_transcript()}</Text>}</View>;
  }

  const blocked = detail.messageBlocked ? subagentProblemText(detail.messageBlocked) : '';
  const blockedLabel = blocked && blocked !== detail.messageBlocked ? blocked
    : ended === 'finished' ? m.activity_read_only_done() : ended ? m.activity_read_only_failed() : m.native_subagent_message_unavailable();
  const answer = reply || (ended && !steps.length ? detail.lastText.trim() : '');
  const allOpen = openable.length > 0 && openable.every(step => opened.has(step.id));
  // Sem etapa nenhuma, diz por quê; parado com a resposta à vista, não falta nada.
  const empty = shown.length ? '' : filter ? m.activity_filter_empty({ tool: nomeFerramenta(filter) })
    : detail.ilegivel ? m.atividade_sub_ilegivel()
      : running ? (detail.toolCalls > 0 ? m.atividade_sem_transcript() : m.atividade_pensando())
        : answer || detail.problema ? '' : m.atividade_sem_transcript();

  return (
    <KeyboardAvoidingView style={styles.wrap} behavior="padding" automaticOffset>
      {errorNotice}
      <ScrollWatch.Provider value={scrollWatch.value}>
      <StepClock running={running}>
      <LegendList
        style={styles.list}
        data={shown}
        extraData={renderStep}
        keyExtractor={keyOf}
        renderItem={renderStep}
        recycleItems={false}
        estimatedItemSize={52}
        maintainVisibleContentPosition
        nestedScrollEnabled
        scrollsChildToFocus={false}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
        contentContainerStyle={styles.content}
        onScroll={scrollWatch.onScroll}
        scrollEventThrottle={100}
        ListHeaderComponent={
          <View style={styles.head}>
            <PauseOffScreen><StatusCard detail={detail} status={status} /></PauseOffScreen>
            {detail.tools.length > 0 ? (
              <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.filters} contentContainerStyle={styles.filtersRow} accessibilityLabel={m.activity_filter_label()}>
                <FilterChip label={m.activity_filter_all()} count={String(detail.toolCalls)} active={!filter} onPress={() => setFilter(null)} />
                {detail.tools.map(tool => <FilterChip key={tool.name} label={nomeFerramenta(tool.name)} count={`×${tool.count}`} active={filter === tool.name}
                  onPress={() => setFilter(current => (current === tool.name ? null : tool.name))} />)}
              </ScrollView>
            ) : null}
            {answer ? (
              <View style={[styles.card, status === 'failed'
                ? { borderColor: withAlpha(theme.tokens.status.error, 0.3), backgroundColor: withAlpha(theme.tokens.status.error, 0.08, 'transparent') }
                : { borderColor: theme.tokens.border.default, backgroundColor: superficie(theme) }]}>
                <Text style={[styles.eyebrow, { color: theme.tokens.text.muted }]} accessibilityRole="header">{status === 'failed' ? m.activity_what_happened() : m.activity_reply()}</Text>
                <Prose compact markdown={answer} />
              </View>
            ) : null}
            {prompt ? <Request text={prompt} /> : null}
            {shown.length || empty ? (
              <Section title={filter ? nomeFerramenta(filter) : m.activity_steps()} action={openable.length ? (
                <Pressable style={styles.textAction} accessibilityRole="button" onPress={() => setOpened(before => {
                  const next = new Set(before);
                  for (const step of openable) { if (allOpen) next.delete(step.id); else next.add(step.id); }
                  return next;
                })}>
                  <Text style={[styles.textActionLabel, { color: theme.tokens.pill.working.fg }]}>{allOpen ? m.activity_steps_collapse() : m.activity_steps_expand()}</Text>
                </Pressable>
              ) : undefined}>
                {older ? (
                  <Pressable style={styles.older} accessibilityRole="button" disabled={loading} onPress={() => setLimit(limit + 200)}>
                    {loading ? <ActivityIndicator size="small" color={theme.tokens.text.muted} /> : <Icon name="ChevronUp" size={14} color={theme.tokens.text.muted} />}
                    <Text style={[styles.textActionLabel, { color: theme.tokens.text.secondary }]}>{m.activity_steps_older()}</Text>
                  </Pressable>
                ) : null}
                {empty ? <Text style={[styles.empty, { color: theme.tokens.text.muted }]}>{empty}</Text> : null}
              </Section>
            ) : null}
          </View>
        }
      />
      </StepClock>
      </ScrollWatch.Provider>
      {readOnly ? null : (
        <Composer agent={detail.agentType || m.atividade_subagente()} canMessage={!!detail.canMessage} blocked={blockedLabel}
          onSend={(text) => sendSubagentMessage(sessionName, agentId, text, server)}
          onSent={(text) => { setSent(before => new Set(before).add(text)); setRetry(value => value + 1); }} />
      )}
    </KeyboardAvoidingView>
  );
}

const NOTHING: ReadonlySet<string> = new Set();
const keyOf = (step: SubagentStep) => step.id;

/** O campo de mensagem. Guarda o próprio rascunho: digitar não redesenha as etapas, e ele volta se o envio ficou bloqueado
 *  por um tempo. */
function Composer({ agent, canMessage, blocked, onSend, onSent }: {
  agent: string; canMessage: boolean; blocked: string; onSend: (text: string) => Promise<unknown>; onSent: (text: string) => void;
}) {
  const { theme } = useUnistyles();
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  const [sendError, setSendError] = useState('');
  const alive = useRef(true);
  const sendPending = useRef(false);
  const label = m.native_subagent_composer({ agent });
  const idle = sending || !text.trim();

  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; };
  }, []);

  async function send() {
    if (!canMessage || !text.trim() || sendPending.current) return;
    if (!hasAiConsent() && !(await ensureAiConsent())) return;
    sendPending.current = true;
    setSending(true);
    setSendError('');
    try {
      await onSend(text);
      if (!alive.current) return;
      onSent(text.trim());
      setText('');
    } catch (e) {
      if (alive.current) setSendError(sendFailure(e));
    } finally {
      if (alive.current) {
        sendPending.current = false;
        setSending(false);
      }
    }
  }

  return (
    <>
      {sendError ? <Text accessibilityRole="alert" style={[styles.err, { color: theme.tokens.status.error }]}>{sendError}</Text> : null}
      {canMessage ? (
        <View style={[styles.composer, { borderTopColor: theme.tokens.border.subtle }]}>
          <TextInput
            style={[styles.input, { color: theme.tokens.text.primary, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.4) }]}
            value={text}
            onChangeText={setText}
            editable={!sending}
            multiline
            placeholder={label}
            placeholderTextColor={theme.tokens.text.muted}
            accessibilityLabel={label}
          />
          <Pressable accessibilityRole="button" accessibilityLabel={sending ? m.native_sending() : m.native_send()} disabled={idle} onPress={() => void send()}
            style={[styles.send, idle ? { borderColor: theme.tokens.border.subtle } : { borderColor: withAlpha(theme.tokens.accent.base, 0.35), backgroundColor: theme.tokens.accent.dim }]}>
            <Icon name="Send" color={idle ? theme.tokens.text.muted : theme.tokens.pill.working.fg} />
          </Pressable>
        </View>
      ) : <Text style={[styles.readOnly, { color: theme.tokens.text.muted, borderTopColor: theme.tokens.border.subtle }]}>{blocked}</Text>}
    </>
  );
}

function sendFailure(e: unknown): string {
  const failure = e as { code?: string; envelope?: { params?: Record<string, unknown> } } | null;
  const code = failure?.code;
  if (code === 'erro_subagente_mensagem_recusada') return m.erro_subagente_mensagem_recusada({ reason: String(failure?.envelope?.params?.reason ?? '') });
  const translated = code ? subagentProblemText(code) : '';
  return code && translated !== code ? translated : e instanceof Error ? e.message : String(e);
}

/** O estado em uma olhada: a ação de agora, ou como e quando terminou. */
function StatusCard({ detail, status }: { detail: SubagentRun; status: SubagentStatus }) {
  const { theme } = useUnistyles();
  const running = status === 'running';
  const failed = status === 'failed';
  const outcome = outcomeOf(status);
  const tone = running ? theme.tokens.accent.base : outcome === 'unsure' ? null : outcomeColors(theme, outcome).fg;
  const mono = [styles.statusTime, { color: tone ?? theme.tokens.text.muted }];
  const started = Date.parse(detail.startedAt);
  const at = endOrLastNews(detail);
  const label = failed ? m.subagent_row_failed() : status === 'finished' ? m.native_agent_done()
    : status === 'silent' ? m.atividade_sem_noticia({ t: formatElapsed((Date.now() - lastNews(detail)) / 1000) }) : m.atividade_estado_indisponivel();
  const known = knownCalls(detail);
  const calls = known === null ? '' : callsLabel(known);
  const dot = calls ? '· ' : '';
  const clock = at ? endClock(at) : '';
  // Com a data na frente ("23/12 23:59"), o "às" não cabe.
  const when = failed || clock.includes(' ') ? clock : m.activity_ended_at({ h: clock });
  const problem = detail.problema ? subagentProblemText(detail.problema) : '';
  return (
    <View style={[styles.card, tone ? { borderColor: withAlpha(tone, 0.3), backgroundColor: withAlpha(tone, 0.1, 'transparent') }
      : { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme) }]}>
      <View style={styles.statusTop}>
        <View style={styles.slot}>{running ? <LiveOrb activity={liveAction(detail).activity} /> : <OutcomeIcon outcome={outcome} />}</View>
        {running ? <ActionText action={liveAction(detail)} strong /> : <Text style={[styles.statusLabel, { color: theme.tokens.text.primary }]}>{label}</Text>}
        {running ? (started ? <Elapsed since={started / 1000} style={mono} /> : null)
          : outcome !== 'unsure' && at >= started ? <Text style={mono}>{formatDuration((at - started) / 1000)}</Text> : null}
      </View>
      <View style={styles.statusFoot}>
        {calls ? <Text style={[styles.footText, { color: theme.tokens.text.secondary }]}>{calls}</Text> : null}
        {running ? <Elapsed since={lastNews(detail) / 1000} style={[styles.footText, { color: theme.tokens.text.secondary }]} format={(t) => dot + m.activity_updated_ago({ t })} />
          : outcome !== 'unsure' && clock ? <Text style={[styles.footText, { color: theme.tokens.text.secondary }]}>{dot + when}</Text> : null}
      </View>
      {problem ? <Text style={[styles.err, styles.start, { color: theme.tokens.status.error }]} accessibilityRole="alert">{problem}</Text> : null}
    </View>
  );
}

function FilterChip({ label, count, active, onPress }: { label: string; count: string; active: boolean; onPress: () => void }) {
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  return (
    <Tap onPress={() => { haptic.selection(); onPress(); }} label={`${label} ${count}`} selected={active} style={styles.chipTouch}>
      <View style={[styles.chip, active ? { backgroundColor: theme.tokens.accent.dim, borderColor: withAlpha(accent, 0.35) } : { backgroundColor: theme.tokens.fillSubtle, borderColor: 'transparent' }]}>
        <Text style={[styles.chipText, { color: active ? theme.tokens.text.primary : theme.tokens.text.secondary }]}>{label}</Text>
        <Text style={[styles.chipCount, { color: theme.tokens.text.muted }]}>{count}</Text>
      </View>
    </Tap>
  );
}

/** O que pediram a ele: duas linhas, e o texto inteiro ao tocar. */
function Request({ text }: { text: string }) {
  const { theme } = useUnistyles();
  const [open, setOpen] = useState(false);
  const preview = useMemo(() => plainMarkdown(text.slice(0, 600)), [text]);
  return (
    <View style={[styles.request, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.4) }]}>
      <Pressable onPress={() => setOpen(value => !value)} accessibilityRole="button" accessibilityLabel={m.activity_request()} accessibilityState={{ expanded: open }}
        style={({ pressed }) => [styles.requestHead, pressed && { backgroundColor: theme.tokens.bg.hover }]}>
        <View style={styles.requestTop}>
          <Icon name="FileText" size={15} color={theme.tokens.text.secondary} />
          <Text style={[styles.requestLabel, { color: theme.tokens.text.secondary }]}>{m.activity_request()}</Text>
          <DisclosureChevron open={open} size={15} color={theme.tokens.text.muted} />
        </View>
        {open ? null : <Text style={[styles.requestText, { color: theme.tokens.text.muted }]} numberOfLines={2}>{preview}</Text>}
      </Pressable>
      {open ? <View style={styles.requestBody}><Prose compact color={theme.tokens.text.secondary} markdown={text} /></View> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  center: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], padding: theme.base.space[4] },
  muted: { fontSize: theme.base.text.sm, textAlign: 'center' },
  err: { fontSize: theme.base.text.sm, textAlign: 'center' },
  start: { textAlign: 'left' },
  wrap: { flex: 1, minHeight: 0 },
  notice: { alignItems: 'center', paddingTop: theme.base.space[2], paddingHorizontal: theme.base.space[4] },
  retry: { minHeight: 44, minWidth: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[3] },
  list: { flex: 1, minHeight: 0 },
  content: { paddingBottom: theme.base.space[5] },
  head: { gap: theme.base.space[3], paddingTop: theme.base.space[3], paddingBottom: theme.base.space[1], paddingHorizontal: theme.base.space[4] },
  card: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3], gap: theme.base.space[2] },
  statusTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  slot: { width: 22, height: 22, alignItems: 'center', justifyContent: 'center' },
  statusLabel: { ...theme.type.label, flex: 1, minWidth: 0 },
  statusTime: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  statusFoot: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1] },
  footText: { fontSize: theme.base.text.xxs, fontVariant: ['tabular-nums'] },
  // De ponta a ponta: a faixa rola por baixo das margens da folha.
  filters: { marginHorizontal: -theme.base.space[4] },
  filtersRow: { gap: theme.base.space[2], paddingHorizontal: theme.base.space[4] },
  chipTouch: { minHeight: 44, justifyContent: 'center' },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 34, paddingHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.full },
  chipText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  chipCount: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs, fontVariant: ['tabular-nums'] },
  eyebrow: { fontSize: theme.base.text.xxxs, fontWeight: theme.base.weight.semibold },
  request: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  requestHead: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[2] },
  requestTop: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44 },
  requestLabel: { flex: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  requestText: { ...theme.type.meta },
  requestBody: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[4] },
  textAction: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  textActionLabel: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  older: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], minHeight: 44 },
  empty: { fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[1], paddingVertical: theme.base.space[2] },
  readOnly: { textAlign: 'center', fontSize: theme.base.text.xxs, borderTopWidth: 1, paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3] },
  composer: { flexDirection: 'row', alignItems: 'flex-end', gap: theme.base.space[2], borderTopWidth: 1, paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[3] },
  input: { flex: 1, minHeight: 44, maxHeight: 120, borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], fontSize: theme.base.text.sm },
  send: { width: 44, height: 44, borderWidth: 1, borderRadius: theme.base.radius.md, alignItems: 'center', justifyContent: 'center' },
}));
