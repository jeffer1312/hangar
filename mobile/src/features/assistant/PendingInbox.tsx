import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, AppState, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  assistantInbox, assistantPendingPr, canMergeReview, errorText, getOpenAssistantPendings, getReviewForServer, listOpenAssistantCards, providerName,
  ASSISTANT_ANSWER_MAX,
  type AssistantCard, type AssistantInboxGroup, type AssistantPending, type AssistantTaskSuggestion, type Provider, type ReviewDetail, type Server,
} from '@hangar/core';
import { mkMutedMarkdownStyle } from '../../chat/AssistantBubble';
import { openTextLink } from '../../chat/openTextLink';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { withAlpha } from '../config/colors';
import { Button, Collapse, Spinner, Tap, usePalette } from './AssistantPageParts';
import {
  answerItem, clearItem, flushInbox, forgetRows, goneRows, mergeInboxPr, queueInbox, refreshInbox, replyItem, undoInbox, useInbox,
  type InboxKind, type InboxRow,
} from './inbox';
import { useAssistantLive } from './model';
import { OpenCardRows, OpenCardsToolbar, useOpenCards, type BatchDismissResult } from './OpenCardsList';
import { pendingWhen } from './page';
import { splitSessionRef } from './suggestion';
import { launchCard, type SuggestionHandlers } from './SuggestionCard';
import { cardSends, currentLaunch, useSuggestionState } from './suggestionState';
import { UndoToast } from './UndoToast';
import * as m from '@hangar/core/src/paraglide/messages';

export interface InboxHandlers {
  suggestion: SuggestionHandlers;
  /** Fecha a folha e abre a sessão (`nome` ou `servidor::nome`). */
  onOpenSession: (session: string) => void;
  /** Fecha a folha e roda depois que ela sai: o iPhone não apresenta outra durante a saída. */
  onLeave: (then: () => void) => void;
}

const NO_ROWS: Readonly<Record<string, InboxRow>> = {};
// Altura do aviso com o vão: a segunda leva fica em cima da primeira.
const TOAST_STEP = 56;
// Resposta mais longa que isto vai embaixo do texto, inteira: o rótulo é o que será enviado.
const SHORT_ANSWER = 18;

const SENDING: Record<InboxKind, (count: number) => string> = {
  answers: (count) => (count === 1 ? m.assistant_inbox_sending_answers_one() : m.assistant_inbox_sending_answers_many({ count })),
  messages: (count) => (count === 1 ? m.assistant_inbox_sending_messages_one() : m.assistant_inbox_sending_messages_many({ count })),
  clear: (count) => (count === 1 ? m.assistant_inbox_clearing_one() : m.assistant_inbox_clearing_many({ count })),
};

/** A tirada some na hora; a resposta fica na linha até sair. */
const hidden = (row: InboxRow | undefined) => row?.phase === 'gone' || (!!row && 'kind' in row && row.kind === 'clear');

/** "Esperando você": todas as pendências abertas, pela ação que o dono precisa fazer, e os cartões que nenhuma cita. */
export function PendingInbox({ server, handlers, onBatchDismissed }: {
  server: Server; handlers: InboxHandlers; onBatchDismissed: (result: BatchDismissResult) => void;
}) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const [pendings, setPendings] = useState<AssistantPending[] | null>(null);
  const read = useCallback(async (from: Server) => {
    const gone = goneRows(from.id);
    const [open, cards] = await Promise.all([getOpenAssistantPendings(from), listOpenAssistantCards(from)]);
    return { ...cards, apply: () => { setPendings(open.pendings); forgetRows(from.id, gone); } };
  }, []);
  const cards = useOpenCards(server, onBatchDismissed, read);
  const { items, error, load } = cards;
  const changes = useAssistantLive((s) => s.byServer[server.id]?.changes ?? 0);
  const pendingsRev = useAssistantLive((s) => s.byServer[server.id]?.pendingsRev ?? 0);
  const settled = useInbox((s) => s.settled[server.id] ?? 0);
  useEffect(() => { void load(); }, [load, changes, pendingsRev, settled]);

  const serverId = server.id;
  useEffect(() => {
    useInbox.setState({ shown: serverId });
    // Em segundo plano o relógio do app para: o que esperava o prazo sai antes.
    const sub = AppState.addEventListener('change', (next) => { if (next === 'background') flushInbox(serverId); });
    return () => {
      sub.remove();
      useInbox.setState({ shown: null });
      flushInbox(serverId);
    };
  }, [serverId]);

  const rows = useInbox((s) => s.rows[serverId]) ?? NO_ROWS;
  const batches = useInbox((s) => s.batches).filter((b) => b.serverId === serverId);
  const [open, setOpen] = useState<Partial<Record<AssistantInboxGroup, boolean>>>({ asks: true });
  const inbox = useMemo(() => (pendings && items ? assistantInbox(pendings, items) : null), [pendings, items]);
  const byId = useMemo(() => new Map((items ?? []).map((x) => [x.card.id, x.card])), [items]);

  const rowOf = (p: AssistantPending) => {
    const row = rows[p.id];
    return row?.phase === 'error' && row.updatedAt !== p.updated_at ? undefined : row;
  };
  const listed = (group: AssistantInboxGroup) => inbox?.[group].filter((p) => !hidden(rowOf(p))) ?? [];
  const asks = listed('asks');
  const replies = listed('replies');
  const prs = listed('prs');
  const stale = listed('stale');
  const singles = listed('singles');
  const loose = inbox?.loose ?? [];
  const total = asks.length + replies.length + prs.length + stale.length + singles.length + loose.length;
  // A que falhou não volta no lote: pode ter chegado, ou a sessão já andou.
  const idle = (list: readonly AssistantPending[]) => list.filter((p) => !rowOf(p));
  const group = (id: AssistantInboxGroup) => ({
    open: !!open[id], onToggle: () => { haptic.selection(); setOpen((o) => ({ ...o, [id]: !o[id] })); },
  });
  const reply = (p: AssistantPending) => replyItem(server, p, p.reply_card!);
  const clear = (list: readonly AssistantPending[]) => queueInbox(serverId, 'clear', list.map((p) => clearItem(server, p)));
  const asksIdle = idle(asks);
  const repliesIdle = idle(replies);
  const staleIdle = idle(stale);

  return <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.wrap}>
    <View style={styles.header}>
      <View style={styles.titleRow}>
        <Icon name="Lightbulb" size={18} color={theme.tokens.accent.base} />
        <Text style={styles.title} accessibilityRole="header">{m.assistant_inbox_title()}</Text>
        {total ? <View style={[styles.countPill, { backgroundColor: withAlpha(theme.tokens.accent.base, 0.14) }]}>
          <Text style={[styles.countText, { color: theme.tokens.accent.base }]}>{total}</Text>
        </View> : null}
      </View>
      {error ? <Notice text={error} error /> : null}
      {error && inbox ? <View style={styles.actions}><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} /></View> : null}
    </View>
    {!inbox ? <View style={styles.centered}>
      {error ? <Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load()} />
        : <><ActivityIndicator /><Text style={styles.muted}>{m.assistant_loading()}</Text></>}
    </View> : !total ? <View style={styles.centered}>
      <Icon name="Check" size={22} color={theme.tokens.text.muted} />
      <Text style={styles.muted}>{m.assistant_inbox_empty()}</Text>
    </View> : <ScrollView keyboardShouldPersistTaps="handled"
      contentContainerStyle={[styles.list, { paddingBottom: theme.base.space[4] + batches.length * TOAST_STEP }]}>
      {asks.length ? <Group {...group('asks')} icon="MessageCircle" tint={theme.tokens.status.warning} hint={m.assistant_inbox_asks_hint()}
        title={asks.length === 1 ? m.assistant_inbox_asks_one() : m.assistant_inbox_asks_many({ count: asks.length })}
        action={asksIdle.length ? <Button kind="primary"
          label={asksIdle.length === 1 ? m.assistant_inbox_answer_one() : m.assistant_inbox_answer_many({ count: asksIdle.length })}
          onPress={() => queueInbox(serverId, 'answers', asksIdle.map((p) => answerItem(server, p, p.ask!.answers[0])))} /> : null}>
        {asks.map((p) => <AskRow key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers} />)}
      </Group> : null}
      {replies.length ? <Group {...group('replies')} icon="Send" tint={theme.tokens.accent.base} hint={m.assistant_inbox_replies_hint()}
        title={replies.length === 1 ? m.assistant_inbox_replies_one() : m.assistant_inbox_replies_many({ count: replies.length })}
        action={repliesIdle.length ? <Button kind="primary"
          label={repliesIdle.length === 1 ? m.assistant_inbox_send_one() : m.assistant_inbox_send_many({ count: repliesIdle.length })}
          onPress={() => queueInbox(serverId, 'messages', repliesIdle.map(reply))} /> : null}>
        {replies.map((p) => {
          const title = p.who ?? p.title;
          return <InboxLine key={p.id} title={title} body={p.who ? p.title : undefined} row={rowOf(p)}
            action={<RowButton label={m.assistant_inbox_send_one()} title={title} onPress={() => queueInbox(serverId, 'messages', [reply(p)])} />}
            detail={<PendingDetail pending={p} title={title} handlers={handlers} draft={draftOf(byId.get(p.reply_card!))} />} />;
        })}
      </Group> : null}
      {prs.length ? <PrGroup {...group('prs')} server={server} prs={prs} rowOf={rowOf} handlers={handlers} onClear={(p) => clear([p])} /> : null}
      {stale.length ? <Group {...group('stale')} icon="Eraser" tint={theme.tokens.status.success} hint={m.assistant_inbox_stale_hint()}
        title={stale.length === 1 ? m.assistant_inbox_stale_one() : m.assistant_inbox_stale_many({ count: stale.length })}
        action={staleIdle.length ? <Button kind="primary"
          label={staleIdle.length === 1 ? m.assistant_inbox_clear_one() : m.assistant_inbox_clear_many({ count: staleIdle.length })}
          onPress={() => clear(staleIdle)} /> : null}>
        {stale.map((p) => <InboxLine key={p.id} title={p.title} body={p.stale} row={rowOf(p)}
          action={<RowButton label={m.assistant_inbox_clear_one()} title={p.title} onPress={() => clear([p])} />}
          detail={<PendingDetail pending={p} title={p.title} handlers={handlers} />} />)}
      </Group> : null}
      {singles.length ? <Text style={styles.section} accessibilityRole="header">{m.assistant_inbox_singles()}</Text> : null}
      {singles.map((p) => <SingleCard key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers}
        reply={p.reply_card ? byId.get(p.reply_card) : undefined} task={p.task_card ? byId.get(p.task_card) : undefined} onClear={() => clear([p])} />)}
      {loose.length ? <>
        <Text style={styles.section} accessibilityRole="header">{m.assistant_cards_inbox_title()}</Text>
        <OpenCardsToolbar state={cards} items={loose} />
        <OpenCardRows state={cards} items={loose} />
      </> : null}
    </ScrollView>}
    {batches.map((b, i) => <View key={b.id} style={{ transform: [{ translateY: -i * TOAST_STEP }] }}>
      <UndoToast text={SENDING[b.kind](b.items.length)} restartAt={b.at} onUndo={() => undoInbox(b.id)} onDone={() => {}} />
    </View>)}
    <View style={{ height: insets.bottom }} />
  </KeyboardAvoidingView>;
}

/** O texto que sai no envio, montado pelo servidor. */
const draftOf = (card: AssistantCard | undefined) => (card?.type === 'action' ? card.preview : undefined);

/** Um grupo que abre e fecha: o título contado, a linha de apoio e o botão que age em todas. */
function Group({ icon, tint, title, hint, action, open, onToggle, children }: {
  icon: IconName; tint: string; title: string; hint: string; action?: ReactNode; open: boolean; onToggle: () => void; children: ReactNode;
}) {
  const p = usePalette();
  return <View style={[styles.card, { backgroundColor: p.s1, borderColor: p.line }]}>
    <View style={styles.groupHead}>
      <Pressable onPress={onToggle} style={styles.groupToggle} accessibilityRole="button" accessibilityState={{ expanded: open }}
        accessibilityLabel={`${title}. ${hint}`}>
        <View style={[styles.tile, { backgroundColor: withAlpha(tint, 0.14) }]}><Icon name={icon} size={16} color={tint} /></View>
        <View style={styles.texts}>
          <Text style={styles.groupTitle}>{title}</Text>
          <Text style={styles.body}>{hint}</Text>
        </View>
      </Pressable>
      {action}
      <Pressable onPress={onToggle} hitSlop={14} accessible={false} importantForAccessibility="no-hide-descendants">
        <DisclosureChevron open={open} size={16} color={p.sub} />
      </Pressable>
    </View>
    <Collapse open={open}>{children}</Collapse>
  </View>;
}

/** Botão da linha: o rótulo inteiro, porque na resposta ele é o texto enviado, e o nome falado diz de qual linha é. */
function RowButton({ label, title, onPress, primary, busy }: { label: string; title: string; onPress: () => void; primary?: boolean; busy?: boolean }) {
  const p = usePalette();
  return <Tap onPress={onPress} disabled={busy} label={`${label} ${title}`} hitSlop={4}
    style={[styles.rowBtn, primary ? { backgroundColor: p.acc, borderColor: p.acc } : { backgroundColor: p.s2, borderColor: p.line2 }]}>
    {busy ? <Spinner size={12} /> : null}
    <Text style={[styles.rowBtnText, { color: primary ? p.onAcc : p.ink }]}>{label}</Text>
  </Tap>;
}

/** O andamento no lugar do botão; `null` quando a linha está livre. */
function progressOf(row: InboxRow | undefined): { text: string; done: boolean } | null {
  switch (row?.phase) {
    case 'waiting': case 'sending': return { text: m.assistant_inbox_waiting_send(), done: false };
    case 'merging': return { text: m.assistant_inbox_merging(), done: false };
    case 'merged': return { text: m.assistant_inbox_merged(), done: true };
    default: return null;
  }
}

/** Uma linha: tocar nela abre o detalhe. `note` é texto do modelo em Markdown; `below` fica embaixo do texto, como as ações largas. */
function InboxLine({ title, body, note, row, error, action, below, detail, first }: {
  title: string; body?: string; note?: string; row?: InboxRow; error?: string; action?: ReactNode; below?: ReactNode; detail: ReactNode; first?: boolean;
}) {
  const { theme } = useUnistyles();
  const p = usePalette();
  const muted = useMemo(() => mkMutedMarkdownStyle(theme), [theme]);
  const [open, setOpen] = useState(false);
  const progress = progressOf(row);
  const problem = row?.phase === 'error' ? row.text : error;
  return <View style={[styles.line, first ? null : { borderTopWidth: 1, borderTopColor: p.line }]}>
    <View style={styles.lineHead}>
      <Pressable onPress={() => { haptic.selection(); setOpen((v) => !v); }} hitSlop={6} style={styles.texts} accessibilityRole="button"
        accessibilityState={{ expanded: open }}>
        <Text style={styles.lineTitle}>{title}</Text>
        {body ? <Text style={styles.body}>{body}</Text> : null}
      </Pressable>
      {progress ? <View style={styles.progress} accessibilityLiveRegion="polite">
        {progress.done ? <Icon name="Check" size={14} color={p.ok} /> : <Spinner size={12} />}
        <Text style={[styles.body, progress.done ? { color: p.ok } : null]}>{progress.text}</Text>
      </View> : action}
    </View>
    {note ? <EnrichedMarkdownText markdown={note} markdownStyle={muted} flavor="github" onLinkPress={({ url }) => openTextLink(url)} /> : null}
    {problem ? <Text selectable accessibilityRole="alert" style={[styles.error, { color: p.danger }]}>{problem}</Text> : null}
    {progress ? null : below}
    <Collapse open={open}>{detail}</Collapse>
  </View>;
}

/** De onde veio, a citação, o rascunho e o caminho até a conversa ou o PR. */
function PendingDetail({ pending: p, title, handlers, draft, children }: {
  pending: AssistantPending; title: string; handlers: InboxHandlers; draft?: string; children?: ReactNode;
}) {
  const c = usePalette();
  const source = handlers.suggestion.sourceName(p.source);
  const when = pendingWhen(p.at);
  const link = p.link;
  const pr = assistantPendingPr(p);
  const session = p.ask?.session ?? p.session;
  return <View style={styles.detail}>
    <Text style={styles.tag}>{p.who ? m.assistant_pending_tag_who({ source, who: p.who, when }) : m.assistant_pending_tag({ source, when })}</Text>
    {p.quote ? <View style={[styles.quote, { borderLeftColor: c.line2 }]}><Text selectable style={styles.quoteText}>{p.quote}</Text></View> : null}
    {draft ? <Text selectable style={[styles.draft, { backgroundColor: c.canvas }]}>{draft}</Text> : null}
    <View style={styles.actions}>
      {pr && link ? <RowButton label={m.assistant_inbox_open_pr()} title={title} onPress={() => openTextLink(link)} /> : null}
      {session ? <RowButton label={m.assistant_inbox_open_session()} title={title} onPress={() => handlers.onOpenSession(session)} />
        : link && !pr ? <RowButton label={m.assistant_inbox_open_session()} title={title} onPress={() => openTextLink(link)} /> : null}
      {children}
    </View>
  </View>;
}

/** A sessão que espera um sim: o botão é a própria resposta, e o detalhe deixa escrever outra. */
function AskRow({ server, pending, row, handlers }: { server: Server; pending: AssistantPending; row?: InboxRow; handlers: InboxHandlers }) {
  const c = usePalette();
  const [other, setOther] = useState<string | null>(null);
  const ask = pending.ask!;
  const answer = ask.answers[0];
  const title = splitSessionRef(ask.session).name;
  const send = (text: string) => queueInbox(server.id, 'answers', [answerItem(server, pending, text)]);
  const button = <RowButton label={answer} title={title} onPress={() => send(answer)} />;
  const short = answer.length <= SHORT_ANSWER;
  return <InboxLine title={title} body={ask.question} row={row} action={short ? button : null}
    below={short ? null : <View style={styles.actions}>{button}</View>}
    detail={<>
      <PendingDetail pending={pending} title={title} handlers={handlers}>
        {other === null && !progressOf(row) ? <RowButton label={m.assistant_inbox_other_answer()} title={title} onPress={() => setOther('')} /> : null}
      </PendingDetail>
      {other !== null && !progressOf(row) ? <View style={styles.other}>
        <TextInput multiline autoFocus value={other} onChangeText={setOther} maxLength={ASSISTANT_ANSWER_MAX}
          accessibilityLabel={m.assistant_inbox_other_answer()} style={[styles.draft, styles.input, { backgroundColor: c.canvas, borderColor: c.line2 }]} />
        <View style={[styles.actions, styles.end]}>
          <Button kind="ghost" label={m.comum_cancelar()} onPress={() => setOther(null)} />
          <Button kind="primary" label={m.assistant_inbox_other_send()} disabled={!other.trim()} onPress={() => send(other.trim())} />
        </View>
      </View> : null}
    </>} />;
}

/** "Decidir um por um": as respostas possíveis, a tarefa ou a conversa, e sempre o "Já resolvi". */
function SingleCard({ server, pending: p, row, reply, task: card, handlers, onClear }: {
  server: Server; pending: AssistantPending; row?: InboxRow; reply?: AssistantCard; task?: AssistantCard; handlers: InboxHandlers; onClear: () => void;
}) {
  const c = usePalette();
  const task: AssistantTaskSuggestion | null = card?.type === 'task' ? card : null;
  const sends = useSuggestionState((s) => !!task && cardSends(task, s.newSession));
  const launch = useSuggestionState((s) => (task ? s.launch[task.id] : undefined));
  const answers = p.ask?.answers ?? [];
  const session = p.ask?.session ?? p.session;
  const draft = draftOf(reply);
  const start = (from: AssistantTaskSuggestion) => {
    const { created, edits } = useSuggestionState.getState();
    const run = () => void launchCard(from, {
      ...handlers.suggestion, commit: (next) => { handlers.suggestion.commit(next); refreshInbox(server.id); },
    });
    // Sem pasta o Iniciar abre a folha de escolha, que não pode vir por cima desta.
    if (!sends && !created[from.id] && !currentLaunch(from, edits).cwd) handlers.onLeave(run);
    else run();
  };
  return <View style={[styles.card, { backgroundColor: c.s1, borderColor: c.line }]}>
    <InboxLine first title={p.title} body={p.ask?.question} note={p.ask ? undefined : p.why} row={row}
      error={launch?.phase === 'error' ? launch.error : undefined}
      below={<View style={styles.actions}>
        {answers.map((answer) => <RowButton key={answer} label={answer} title={p.title}
          onPress={() => queueInbox(server.id, 'answers', [answerItem(server, p, answer)])} />)}
        {task ? <RowButton label={sends ? m.assistant_suggest_send() : m.assistant_start()} title={p.title} onPress={() => start(task)}
          busy={launch?.phase === 'busy' || launch?.phase === 'done'} />
          : session && !answers.length ? <RowButton label={m.assistant_inbox_open_session()} title={p.title} onPress={() => handlers.onOpenSession(session)} /> : null}
        <RowButton label={m.assistant_pending_done()} title={p.title} onPress={onClear} />
      </View>}
      detail={<>
        {task ? <View style={styles.detail}>
          <Text selectable style={styles.quoteText}>{task.context}</Text>
          {task.cwd || task.provider ? <Text selectable style={styles.tag}>
            {[task.cwd, task.provider ? providerName(task.provider as Provider) : null].filter(Boolean).join(' · ')}
          </Text> : null}
        </View> : null}
        <PendingDetail pending={p} title={p.title} handlers={handlers} draft={draft}>
          {draft && p.reply_card && !progressOf(row) ? <RowButton label={m.assistant_inbox_send_one()} title={p.title}
            onPress={() => queueInbox(server.id, 'messages', [replyItem(server, p, p.reply_card!)])} /> : null}
        </PendingDetail>
      </>} />
  </View>;
}

type PrRead = 'loading' | { detail: ReviewDetail } | { error: string };
const BLOCKERS: Record<string, () => string> = {
  not_open: m.native_review_block_not_open, draft: m.native_review_block_draft, conflict: m.native_review_block_conflict,
  pipeline_failed: m.native_review_block_pipeline_failed, pipeline_running: m.native_review_block_pipeline_running,
  changes_requested: m.native_review_block_changes_requested, approval_required: m.native_review_block_approval_required,
  threads_open: m.native_review_block_threads_open, behind: m.native_review_block_behind, checking: m.native_review_block_checking,
  not_allowed: m.native_review_block_not_allowed, blocked: m.native_review_block_blocked,
};
function blockedText(detail: ReviewDetail): string {
  const codes = new Set(detail.merge.blockers);
  // O provedor pode aceitar o merge com o CI rodando ou falho; o app não, e diz por quê.
  if (detail.pipeline === 'running' || detail.pipeline === 'pending') codes.add('pipeline_running');
  if (detail.pipeline === 'failed') codes.add('pipeline_failed');
  if (!codes.size) codes.add('checking');
  return m.native_review_blocked({ motivos: [...codes].map((code) => (BLOCKERS[code] ?? m.native_review_block_blocked)()).join(', ') });
}

/** Os PRs: cada um é lido agora no provedor, e o merge é sempre um por um. */
function PrGroup({ server, prs, rowOf, handlers, onClear, open, onToggle }: {
  server: Server; prs: readonly AssistantPending[]; rowOf: (p: AssistantPending) => InboxRow | undefined; handlers: InboxHandlers;
  onClear: (p: AssistantPending) => void; open: boolean; onToggle: () => void;
}) {
  const { theme } = useUnistyles();
  const [reads, setReads] = useState<Record<string, PrRead>>({});
  const read = useCallback(async (p: AssistantPending) => {
    const target = assistantPendingPr(p);
    if (!target) return;
    const put = (next: PrRead) => setReads((r) => ({ ...r, [p.id]: next }));
    put('loading');
    try { put({ detail: await getReviewForServer(server, target) }); } catch (e) { put({ error: errorText(e) }); }
  }, [server]);
  // Lido uma vez por PR e de novo depois de cada falha nossa: o merge sem confirmação pode ter acontecido.
  const asked = useRef(new Map<string, InboxRow | null>());
  useEffect(() => {
    for (const p of prs) {
      const row = rowOf(p);
      const failed = row?.phase === 'error' ? row : null;
      const before = asked.current.get(p.id);
      if (before !== undefined && (!failed || before === failed)) continue;
      asked.current.set(p.id, failed);
      void read(p);
    }
  });
  const states = prs.map((p) => reads[p.id] ?? 'loading');
  const ready = states.filter((s) => s !== 'loading' && 'detail' in s && canMergeReview(s.detail)).length;
  const hint = states.includes('loading') ? m.assistant_inbox_prs_checking()
    : ready === 0 ? m.assistant_inbox_prs_none() : ready === 1 ? m.assistant_inbox_prs_ready_one() : m.assistant_inbox_prs_ready_many({ count: ready });
  return <Group open={open} onToggle={onToggle} icon="GitMerge" tint={theme.tokens.accent.base} hint={hint}
    title={prs.length === 1 ? m.assistant_inbox_prs_one() : m.assistant_inbox_prs_many({ count: prs.length })}>
    {prs.map((p, i) => <PrRow key={p.id} server={server} pending={p} read={states[i]} row={rowOf(p)} handlers={handlers}
      onRetry={() => void read(p)} onClear={() => onClear(p)} />)}
  </Group>;
}

function PrRow({ server, pending: p, read, row, handlers, onRetry, onClear }: {
  server: Server; pending: AssistantPending; read: PrRead; row?: InboxRow; handlers: InboxHandlers; onRetry: () => void; onClear: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const detail = read !== 'loading' && 'detail' in read ? read.detail : null;
  const ready = !!detail && canMergeReview(detail);
  const closed = !!detail && detail.state !== 'open';
  const merge = () => {
    const target = assistantPendingPr(p);
    setConfirming(false);
    if (target) void mergeInboxPr(server, p, target);
  };
  return <InboxLine title={p.title} row={row} error={read !== 'loading' && 'error' in read ? read.error : undefined}
    body={!detail ? read === 'loading' ? m.assistant_inbox_prs_checking() : undefined
      : closed ? m.assistant_inbox_pr_done() : ready ? m.native_review_ready() : blockedText(detail)}
    action={closed ? <RowButton label={m.assistant_inbox_clear_one()} title={p.title} onPress={onClear} />
      : ready ? confirming ? null : <RowButton label={m.assistant_inbox_merge()} title={p.title} onPress={() => setConfirming(true)} />
      : read !== 'loading' && 'error' in read ? <RowButton label={m.assistant_retry()} title={p.title} onPress={onRetry} /> : null}
    below={confirming && ready && detail ? <View style={styles.confirm} accessibilityLiveRegion="polite">
      <Text style={styles.confirmText}>{m.assistant_inbox_merge_confirm({ branch: detail.target })}</Text>
      <View style={[styles.actions, styles.end]}>
        <Button kind="ghost" label={m.comum_cancelar()} onPress={() => setConfirming(false)} />
        <RowButton primary label={m.assistant_inbox_merge()} title={p.title} onPress={merge} />
      </View>
    </View> : null}
    detail={<PendingDetail pending={p} title={p.title} handlers={handlers} />} />;
}

const styles = StyleSheet.create((theme) => ({
  wrap: { flex: 1, paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3] },
  header: { gap: theme.base.space[2], paddingBottom: theme.base.space[3] },
  titleRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  countPill: { paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full },
  countText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, fontVariant: ['tabular-nums'] },
  centered: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[6] },
  muted: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary, textAlign: 'center' },
  list: { gap: theme.base.space[2] },
  section: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.secondary,
    marginTop: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, overflow: 'hidden' },
  groupHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[3] },
  groupToggle: { flex: 1, minWidth: 0, minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  tile: { width: 32, height: 32, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  texts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  groupTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  line: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], gap: theme.base.space[2] },
  lineHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  lineTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  body: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  progress: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  error: { fontSize: theme.base.text.xs },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  end: { justifyContent: 'flex-end' },
  rowBtn: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 36, paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm, borderWidth: 1 },
  rowBtnText: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  detail: { gap: theme.base.space[2], paddingTop: theme.base.space[1] },
  tag: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  quote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2] },
  quoteText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  draft: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary, borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  input: { borderWidth: 1, minHeight: 88, textAlignVertical: 'top' },
  other: { gap: theme.base.space[2], paddingTop: theme.base.space[2] },
  confirm: { gap: theme.base.space[2] },
  confirmText: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
}));
