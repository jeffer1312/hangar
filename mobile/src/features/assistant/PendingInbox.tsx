import { memo, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, AppState, Pressable, ScrollView, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useShallow } from 'zustand/react/shallow';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  assistantDraftText, assistantInbox, assistantOwedPeople, assistantOwedWhen, assistantPendingPr, canMergeReview, errorText, getOpenAssistantPendings,
  getReviewForServer, listOpenAssistantCards, providerName, reviewBlockedText, ASSISTANT_ANSWER_MAX,
  type AssistantCard, type AssistantInboxGroup, type AssistantPending, type AssistantTaskSuggestion, type OpenAssistantPendings, type Provider, type ReviewDetail, type Server,
} from '@hangar/core';
import { mkMutedMarkdownStyle } from '../../chat/AssistantBubble';
import { openTextLink } from '../../chat/openTextLink';
import { DisclosureChevron } from '../../ui/DisclosureChevron';
import { Icon, type IconName } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { Pill } from '../config/PageHeader';
import { Notice } from '../machines/parts';
import { withAlpha } from '../config/colors';
import { PendingOrigin } from './AssistantMessage';
import { Button, Collapse, Spinner, usePalette } from './AssistantPageParts';
import {
  answerItem, clearItem, forgetMergeError, forgetRows, goneRows, mergeFailed, mergeInboxPr, queueInbox, refreshInbox, replyItem, sendCharge, sendWritten,
  snoozeItem, undoInbox, useInbox, writeAnswer, writtenKey,
  type InboxKind, type InboxRow,
} from './inbox';
import { counted, useAssistantLive } from './model';
import { InboxTitle, OpenCardRows, OpenCardsToolbar, useOpenCards, type BatchDismissResult, type DismissUndo } from './OpenCardsList';
import { useServers } from '../../stores/servers';
import { sessionTarget, splitSessionRef } from './suggestion';
import { launchCard, SuggestionIdentities, type SuggestionHandlers } from './SuggestionCard';
import { cardSends, currentLaunch, useSuggestionState } from './suggestionState';
import { TOAST_STEP, UndoToast } from './UndoToast';
import * as m from '@hangar/core/src/paraglide/messages';

export interface InboxHandlers {
  suggestion: SuggestionHandlers;
  /** Fecha a folha e abre a sessão (`nome` ou `servidor::nome`). */
  onOpenSession: (session: string) => void;
  /** Fecha a folha e roda depois que ela sai: o iPhone não apresenta outra durante a saída. */
  onLeave: (then: () => void) => void;
}

const NO_ROWS: Readonly<Record<string, InboxRow>> = {};
// Resposta mais longa que isto vai embaixo do texto, inteira: o rótulo é o que será enviado.
const SHORT_ANSWER = 18;
/** De quanto em quanto tempo o PR que ainda não dá para mesclar é lido de novo. */
const PR_RECHECK_MS = 60_000;

const SENDING: Record<InboxKind, (count: number) => string> = {
  answers: (count) => counted(count, m.assistant_inbox_sending_answers_one, m.assistant_inbox_sending_answers_many),
  messages: (count) => counted(count, m.assistant_inbox_sending_messages_one, m.assistant_inbox_sending_messages_many),
  clear: (count) => counted(count, m.assistant_inbox_clearing_one, m.assistant_inbox_clearing_many),
  snooze: (count) => counted(count, m.assistant_inbox_snoozing_one, m.assistant_inbox_snoozing_many),
};

/** A tirada e a adiada somem na hora; a resposta fica na linha até sair. */
const hidden = (row: InboxRow | undefined) => row?.phase === 'gone' || (!!row && 'kind' in row && (row.kind === 'clear' || row.kind === 'snooze'));

export const useWaitingBatches = (serverId: string) => useInbox(useShallow((s) => s.batches.filter((b) => b.serverId === serverId)));
/** O Desfazer de cada leva no prazo: na folha e, com ela fechada, na conversa. */
export function InboxToasts({ serverId }: { serverId: string }) {
  return useWaitingBatches(serverId).map((b, i) =>
    <UndoToast key={b.id} level={i} text={SENDING[b.kind](b.items.length)} restartAt={b.at} onUndo={() => undoInbox(b.id)} onDone={() => {}} />);
}

const GROUPS: readonly AssistantInboxGroup[] = ['asks', 'replies', 'owed', 'prs', 'stale', 'singles'];

/** As pendências abertas e os cartões da máquina, pelo que o dono precisa fazer. Com `active` falso (coberta por outra tela ou pela folha) não lê nem
 * conta como a lista à vista, e relê ao voltar. `inSight`: o grupo está com as linhas na tela. */
export function usePendingInbox(server: Server, onBatchDismissed: (result: BatchDismissResult) => void, active: boolean, inSight: (group: AssistantInboxGroup) => boolean) {
  const [pendings, setPendings] = useState<OpenAssistantPendings | null>(null);
  const read = useCallback(async (from: Server) => {
    const gone = goneRows(from.id);
    const [open, cards] = await Promise.all([getOpenAssistantPendings(from), listOpenAssistantCards(from)]);
    return { ...cards, apply: () => { setPendings(open); forgetRows(from.id, gone); } };
  }, []);
  const cards = useOpenCards(server, onBatchDismissed, read);
  const { items, error, load } = cards;
  const changes = useAssistantLive((s) => s.byServer[server.id]?.changes ?? 0);
  const pendingsRev = useAssistantLive((s) => s.byServer[server.id]?.pendingsRev ?? 0);
  const settled = useInbox((s) => s.settled[server.id] ?? 0);
  const serverId = server.id;
  const asked = useRef(false);
  useEffect(() => {
    if (!active) return;
    // Cada resposta que sai muda a lista: a releitura é uma só, no fim da leva.
    if (asked.current && useInbox.getState().sending[serverId]) return;
    asked.current = true;
    void load();
  }, [active, load, serverId, changes, pendingsRev, settled]);

  const rows = useInbox((s) => s.rows[serverId]) ?? NO_ROWS;
  const inbox = useMemo(() => (pendings && items ? assistantInbox(pendings.pendings, items, pendings.held_cards) : null), [pendings, items]);
  const sight = active && inbox ? GROUPS.filter(inSight).flatMap((group) => inbox[group].map((p) => p.id)).join('\n') : '';
  useEffect(() => {
    if (!sight) return;
    const mine = { serverId, ids: new Set(sight.split('\n')) };
    useInbox.setState((s) => ({ shown: [...s.shown, mine] }));
    return () => useInbox.setState((s) => ({ shown: s.shown.filter((x) => x !== mine) }));
  }, [serverId, sight]);
  const byId = useMemo(() => new Map((items ?? []).map((x) => [x.card.id, x.card])), [items]);
  const linked = (p: AssistantPending): LinkedCards => ({
    reply: p.reply_card ? byId.get(p.reply_card) : undefined, task: p.task_card ? byId.get(p.task_card) : undefined,
  });

  const rowOf = useCallback((p: AssistantPending) => {
    const row = rows[p.id];
    return row?.phase === 'error' && row.updatedAt !== p.updated_at ? undefined : row;
  }, [rows]);
  const groups = useMemo(() => {
    const listed = (group: AssistantInboxGroup) => inbox?.[group].filter((p) => !hidden(rowOf(p))) ?? [];
    return { asks: listed('asks'), replies: listed('replies'), owed: listed('owed'), prs: listed('prs'), stale: listed('stale'), singles: listed('singles') };
  }, [inbox, rowOf]);
  const clear = (list: readonly AssistantPending[]) => queueInbox(serverId, 'clear', list.map((p) => clearItem(server, p)));
  return { cards, error, load, ready: !!inbox, ...groups, loose: inbox?.loose ?? [], rowOf, linked, clear };
}

/** "Esperando você": todas as pendências abertas, pela ação que o dono precisa fazer, e os cartões que nenhuma cita. */
export const PendingInbox = memo(function PendingInbox({ server, handlers, dismissUndos, onBatchDismissed }: {
  server: Server; handlers: InboxHandlers; dismissUndos: readonly DismissUndo[]; onBatchDismissed: (result: BatchDismissResult) => void;
}) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const serverId = server.id;
  const [open, setOpen] = useState<Partial<Record<AssistantInboxGroup, boolean>>>({ asks: true });
  const { cards, error, load, ready, asks, replies, owed, prs, stale, singles, loose, rowOf, linked, clear } = usePendingInbox(server, onBatchDismissed, true,
    (id) => id === 'singles' || !!open[id]);
  const waiting = useWaitingBatches(serverId).length;
  // Só quais têm texto: a folha não redesenha a cada letra.
  const written = useInbox(useShallow((s) => Object.keys(s.written).filter((key) => s.written[key].text.trim())));
  const [undoError, setUndoError] = useState('');
  const total = asks.length + replies.length + owed.length + prs.length + stale.length + singles.length + loose.length;
  // A que falhou não volta no lote: pode ter chegado, ou a sessão já andou.
  const idle = (list: readonly AssistantPending[]) => list.filter((p) => !rowOf(p));
  const group = (id: AssistantInboxGroup) => ({
    open: !!open[id], onToggle: () => { haptic.selection(); setOpen((o) => ({ ...o, [id]: !o[id] })); },
  });
  // Com outra resposta escrita, a sugerida não é a do dono: ela não vai no lote.
  const asksIdle = idle(asks).filter((p) => !written.includes(writtenKey(serverId, p.id)));
  const repliesIdle = idle(replies);
  const staleIdle = idle(stale);

  return <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.wrap}>
    <View style={styles.header}>
      <InboxTitle title={m.assistant_inbox_title()} count={total} />
      {error || undoError ? <Notice text={error || undoError} error /> : null}
      {error && ready ? <View style={styles.actions}><Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load(true)} /></View> : null}
    </View>
    {!ready ? <View style={styles.centered}>
      {error ? <Pill label={m.assistant_retry()} icon="RotateCw" onPress={() => void load(true)} />
        : <><ActivityIndicator /><Text style={styles.muted}>{m.assistant_loading()}</Text></>}
    </View> : !total ? <View style={styles.centered}>
      <Icon name="Check" size={22} color={theme.tokens.text.muted} />
      <Text style={styles.muted}>{m.assistant_inbox_empty()}</Text>
    </View> : <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag"
      contentContainerStyle={[styles.list, { paddingBottom: theme.base.space[4] + (waiting + dismissUndos.length) * TOAST_STEP }]}>
      {asks.length ? <Group {...group('asks')} icon="MessageCircle" tint={theme.tokens.status.warning} hint={m.assistant_inbox_asks_hint()}
        title={counted(asks.length, m.assistant_inbox_asks_one, m.assistant_inbox_asks_many)}
        action={asksIdle.length ? <Button kind="primary"
          label={counted(asksIdle.length, m.assistant_inbox_answer_one, m.assistant_inbox_answer_many)}
          onPress={() => queueInbox(serverId, 'answers', asksIdle.map((p) => answerItem(server, p, p.ask!.answers[0])))} /> : null}>
        {asks.map((p) => <AskRow key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers} {...linked(p)} />)}
      </Group> : null}
      {replies.length ? <Group {...group('replies')} icon="Send" tint={theme.tokens.accent.base} hint={m.assistant_inbox_replies_hint()}
        title={counted(replies.length, m.assistant_inbox_replies_one, m.assistant_inbox_replies_many)}
        action={repliesIdle.length ? <Button kind="primary"
          label={counted(repliesIdle.length, m.assistant_inbox_send_one, m.assistant_inbox_send_many)}
          onPress={() => queueInbox(serverId, 'messages', repliesIdle.map((p) => replyItem(server, p, p.reply_card!)))} /> : null}>
        {replies.map((p) => <ReplyRow key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers} {...linked(p)} />)}
      </Group> : null}
      {/* Sem botão de grupo: cada cobrança é lida antes de sair. */}
      {owed.length ? <Group {...group('owed')} icon="Hourglass" tint={theme.tokens.status.warning}
        hint={owed.every((p) => linked(p).reply?.type === 'action') ? m.assistant_inbox_owed_hint() : m.assistant_inbox_owed_late()}
        title={counted(assistantOwedPeople(owed), m.assistant_inbox_owed_one, m.assistant_inbox_owed_many)}>
        {owed.map((p) => <OwedRow key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers} reply={linked(p).reply} onClear={() => clear([p])} />)}
      </Group> : null}
      {prs.length ? <PrGroup {...group('prs')} server={server} prs={prs} rowOf={rowOf} linked={linked} handlers={handlers} onClear={(p) => clear([p])} /> : null}
      {stale.length ? <Group {...group('stale')} icon="Eraser" tint={theme.tokens.status.success} hint={m.assistant_inbox_stale_hint()}
        title={counted(stale.length, m.assistant_inbox_stale_one, m.assistant_inbox_stale_many)}
        action={staleIdle.length ? <Button kind="primary"
          label={counted(staleIdle.length, m.assistant_inbox_clear_one, m.assistant_inbox_clear_many)}
          onPress={() => clear(staleIdle)} /> : null}>
        {stale.map((p) => <StaleRow key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers} {...linked(p)} onClear={() => clear([p])} />)}
      </Group> : null}
      {singles.length ? <Text style={styles.section} accessibilityRole="header">{m.assistant_inbox_singles()}</Text> : null}
      {singles.map((p) => <SingleCard key={p.id} server={server} pending={p} row={rowOf(p)} handlers={handlers}
        {...linked(p)} onClear={() => clear([p])} />)}
      {loose.length ? <>
        <Text style={styles.section} accessibilityRole="header">{m.assistant_cards_inbox_title()}</Text>
        <OpenCardsToolbar state={cards} items={loose} />
        <OpenCardRows state={cards} items={loose} />
      </> : null}
    </ScrollView>}
    <InboxToasts serverId={serverId} />
    {dismissUndos.map((u, i) => <UndoToast key={u.dismissal} level={waiting + i} text={u.text} restartAt={u.at} onDone={u.onDone}
      onUndo={() => void u.onUndo().then((problem) => { setUndoError(problem ?? ''); refreshInbox(serverId); })} />)}
    <View style={{ height: insets.bottom }} />
  </KeyboardAvoidingView>;
});

/** Os cartões abertos que a pendência cita. */
interface LinkedCards { reply?: AssistantCard; task?: AssistantCard }
const taskOf = (card: AssistantCard | undefined): AssistantTaskSuggestion | null => (card?.type === 'task' ? card : null);
const useLaunchError = (task: AssistantTaskSuggestion | null) => useSuggestionState((s) => {
  const launch = task ? s.launch[task.id] : undefined;
  return launch?.phase === 'error' ? launch.error : undefined;
});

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

/** O botão da linha mostra o rótulo inteiro, porque na resposta ele é o texto enviado, e o nome falado diz de qual linha é. */
export const inLine = (label: string, title: string) => ({ label, a11yLabel: `${label} ${title}`, wrap: true });

/** O andamento no lugar do botão; `null` quando a linha está livre. */
function progressOf(row: InboxRow | undefined): { text: string; done: boolean } | null {
  switch (row?.phase) {
    case 'waiting': return { text: m.assistant_inbox_waiting_send(), done: false };
    case 'merging': return { text: m.assistant_inbox_merging(), done: false };
    case 'merged': return { text: m.assistant_inbox_merged(), done: true };
    default: return null;
  }
}

const NOTE_BLOCKS = ['paragraph', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'list', 'blockquote'] as const;

/** Uma linha: tocar nela abre o detalhe. `note` é texto do modelo em Markdown; `below` fica embaixo do texto, como as ações largas.
 * `tag`: o que vai pequeno ao lado do título. `control`: quem chama abre e fecha o detalhe; nela o andamento toma o lugar das ações de baixo e do detalhe, que volta com o Desfazer. */
export function InboxLine({ title, tag, body, note, row, error, action, below, detail, first, control }: {
  title: string; tag?: string; body?: ReactNode; note?: string; row?: InboxRow; error?: string; action?: ReactNode; below?: ReactNode; detail: ReactNode; first?: boolean;
  control?: { open: boolean; onToggle: () => void };
}) {
  const { theme } = useUnistyles();
  const p = usePalette();
  // No tamanho das outras linhas: o da conversa passava o do título.
  const muted = useMemo(() => {
    const base = mkMutedMarkdownStyle({ ...theme, tokens: p.tokens, accentText: p.accentText });
    const size = { fontSize: theme.base.text.xs, lineHeight: Math.round(theme.base.text.xs * 1.4) };
    return { ...base, ...Object.fromEntries(NOTE_BLOCKS.map((block) => [block, { ...base[block], ...size }])) };
  }, [theme, p.tokens, p.accentText]);
  const [own, setOwn] = useState(false);
  const progress = progressOf(row);
  const open = control ? control.open && !progress : own;
  const problem = row?.phase === 'error' ? row.text : error;
  const state = progress ? <View style={styles.progress} accessibilityLiveRegion="polite">
    {progress.done ? <Icon name="Check" size={14} color={p.ok} /> : <Spinner size={12} />}
    <Text style={[styles.body, { color: progress.done ? p.ok : p.sub }]}>{progress.text}</Text>
  </View> : null;
  return <View style={[styles.line, first ? null : { borderTopWidth: 1, borderTopColor: p.line }]}>
    <View style={styles.lineHead}>
      <View style={styles.texts}>
        <Pressable onPress={() => { haptic.selection(); if (control) control.onToggle(); else setOwn((v) => !v); }} disabled={!!control && !!progress}
          hitSlop={6} style={styles.lineTexts} accessibilityRole="button" accessibilityState={{ expanded: open }}>
          <Text style={[styles.lineTitle, { color: p.ink }]}>{title}{tag ? <Text style={[styles.lineTag, { color: p.sub }]}>{`  ${tag}`}</Text> : null}</Text>
          {body ? <Text style={[styles.body, { color: p.sub }]}>{body}</Text> : null}
        </Pressable>
        {note ? <EnrichedMarkdownText markdown={note} markdownStyle={muted} flavor="github" onLinkPress={({ url }) => openTextLink(url)} /> : null}
      </View>
      {control ? action : state ?? action}
    </View>
    {problem ? <Text selectable accessibilityRole="alert" style={[styles.error, { color: p.danger }]}>{problem}</Text> : null}
    {control ? state ?? below : state ? null : below}
    <Collapse open={open}>{detail}</Collapse>
  </View>;
}

/** Iniciar a tarefa do cartão ou mandá-la à sessão dela. */
function StartButton({ server, task, title, handlers }: { server: Server; task: AssistantTaskSuggestion; title: string; handlers: InboxHandlers }) {
  const sends = useSuggestionState((s) => cardSends(task, s.newSession));
  const phase = useSuggestionState((s) => s.launch[task.id]?.phase);
  const start = () => {
    const { created, edits } = useSuggestionState.getState();
    const run = () => void launchCard(task, {
      ...handlers.suggestion, commit: (next) => { handlers.suggestion.commit(next); refreshInbox(server.id); },
    });
    // Sem pasta o Iniciar abre a folha de escolha, que não pode vir por cima desta.
    if (!sends && !created[task.id] && !currentLaunch(task, edits).cwd) handlers.onLeave(run);
    else run();
  };
  return <Button {...inLine(sends ? m.assistant_suggest_send() : m.assistant_start(), title)} onPress={start} busy={phase === 'busy' || phase === 'done'} />;
}

/** A tarefa, de onde veio, a citação, o rascunho e o que dá para fazer com a pendência em qualquer grupo. `inRow`: o que a
 * linha já oferece fora do detalhe; `answers`: a linha mostra a pergunta da sessão, e dá para escrever outra resposta. */
export function PendingDetail({ server, pending: p, title, row, handlers, reply, task: card, inRow = [], answers = false }: LinkedCards & {
  server: Server; pending: AssistantPending; title: string; row?: InboxRow; handlers: InboxHandlers; inRow?: readonly ('send' | 'start' | 'done')[]; answers?: boolean;
}) {
  const c = usePalette();
  const task = taskOf(card);
  const launchError = useLaunchError(task);
  const link = p.link;
  const pr = assistantPendingPr(p);
  const ask = p.ask;
  const session = ask?.session ?? p.session;
  const free = !progressOf(row);
  const other = useInbox((s) => s.written[writtenKey(server.id, p.id)] ?? null);
  const offers = (action: 'send' | 'start' | 'done') => free && !inRow.includes(action);
  return <View style={styles.detail}>
    {task ? <>
      <Text selectable style={[styles.quoteText, { color: c.ink }]}>{task.context}</Text>
      {task.cwd || task.provider ? <Text selectable style={[styles.tag, { color: c.ter }]}>
        {[task.cwd, task.provider ? providerName(task.provider as Provider) : null].filter(Boolean).join(' · ')}
      </Text> : null}
      {launchError && !inRow.includes('start') ? <Text selectable accessibilityRole="alert" style={[styles.error, { color: c.danger }]}>{launchError}</Text> : null}
    </> : null}
    <PendingOrigin pending={p} sourceName={handlers.suggestion.sourceName} />
    {reply?.type === 'action' ? <Text selectable style={[styles.draft, { backgroundColor: c.canvas, color: c.ink }]}>{reply.preview}</Text> : null}
    <View style={styles.actions}>
      {reply?.type === 'action' && offers('send') ? <Button {...inLine(m.assistant_inbox_send_one(), title)}
        onPress={() => queueInbox(server.id, 'messages', [replyItem(server, p, reply.id)])} /> : null}
      {task && offers('start') ? <StartButton server={server} task={task} title={title} handlers={handlers} /> : null}
      {pr && link ? <Button {...inLine(m.assistant_inbox_open_pr(), title)} onPress={() => openTextLink(link)} /> : null}
      {session ? <Button {...inLine(m.assistant_inbox_open_session(), title)} onPress={() => handlers.onOpenSession(session)} />
        : link && !pr ? <Button {...inLine(m.assistant_inbox_open_session(), title)} onPress={() => openTextLink(link)} /> : null}
      {ask && answers && free && !other ? <Button {...inLine(m.assistant_inbox_other_answer(), title)}
        onPress={() => writeAnswer(server.id, p.id, { text: '', reply: ask.reply })} /> : null}
      {offers('done') ? <Button {...inLine(m.assistant_pending_done(), title)} onPress={() => queueInbox(server.id, 'clear', [clearItem(server, p)])} /> : null}
      {free ? <Button {...inLine(m.assistant_pending_remind(), title)} onPress={() => queueInbox(server.id, 'snooze', [snoozeItem(server, p)])} /> : null}
    </View>
    {answers && free && other ? <View style={styles.other}>
      <TextInput multiline autoFocus value={other.text} onChangeText={(text) => writeAnswer(server.id, p.id, { ...other, text })} maxLength={ASSISTANT_ANSWER_MAX}
        accessibilityLabel={m.assistant_inbox_other_answer()} style={[styles.draft, styles.input, { backgroundColor: c.canvas, borderColor: c.line2, color: c.ink }]} />
      <View style={[styles.actions, styles.end]}>
        <Button kind="ghost" label={m.comum_cancelar()} onPress={() => writeAnswer(server.id, p.id, null)} />
        <Button kind="primary" label={m.assistant_inbox_other_send()} disabled={!other.text.trim()} onPress={() => sendWritten(server, p)} />
      </View>
    </View> : null}
  </View>;
}

export type RowProps = LinkedCards & { server: Server; pending: AssistantPending; row?: InboxRow; handlers: InboxHandlers; first?: boolean };

/** A mensagem sem resposta: o rascunho já está pronto para sair. */
function ReplyRow({ server, pending: p, row, handlers, reply, task }: RowProps) {
  const title = p.who ?? p.title;
  return <InboxLine title={title} body={p.who ? p.title : undefined} row={row}
    action={<Button {...inLine(m.assistant_inbox_send_one(), title)} onPress={() => queueInbox(server.id, 'messages', [replyItem(server, p, p.reply_card!)])} />}
    detail={<PendingDetail server={server} pending={p} title={title} row={row} handlers={handlers} reply={reply} task={task} inRow={['send']} />} />;
}

/** A que parece já não precisar do dono, com o porquê. */
export function StaleRow({ server, pending: p, row, handlers, reply, task, first, onClear }: RowProps & { onClear: () => void }) {
  return <InboxLine first={first} title={p.title} body={p.stale} row={row}
    action={<Button {...inLine(m.assistant_inbox_clear_one(), p.title)} onPress={onClear} />}
    detail={<PendingDetail server={server} pending={p} title={p.title} row={row} handlers={handlers} reply={reply} task={task} />} />;
}

/** O nome da máquina da sessão citada: a de mesmo nome noutra máquina é outra conversa. */
function useSessionMachine(ref: string | undefined, serverId: string): string | undefined {
  const identities = useContext(SuggestionIdentities);
  const target = ref ? sessionTarget(ref, serverId, serverId, identities) : null;
  const label = useServers((s) => s.servers.find((x) => x.id === target?.serverId)?.label);
  return label ?? (ref ? splitSessionRef(ref).machine ?? undefined : undefined);
}

/** A sessão que espera um sim: o botão é a própria resposta, e o detalhe deixa escrever outra. `lead`: a resposta sugerida no destaque. */
export function AskRow({ server, pending, row, handlers, reply, task, first, lead }: RowProps & { lead?: boolean }) {
  const ask = pending.ask!;
  const answer = ask.answers[0];
  const title = splitSessionRef(ask.session).name;
  const machine = useSessionMachine(ask.session, server.id);
  const button = <Button {...inLine(answer, title)} kind={lead ? 'primary' : 'plain'} onPress={() => queueInbox(server.id, 'answers', [answerItem(server, pending, answer)])} />;
  const short = answer.length <= SHORT_ANSWER;
  return <InboxLine first={first} title={title} tag={machine} body={ask.question} row={row} action={short ? button : null}
    below={short ? null : <View style={styles.actions}>{button}</View>}
    detail={<PendingDetail server={server} pending={pending} title={title} row={row} handlers={handlers} reply={reply} task={task} answers />} />;
}

/** O que alguém ficou de entregar: Cobrar abre a mensagem pronta para ler e mudar, e só o Enviar de lá a manda. */
export function OwedRow({ server, pending: p, row, handlers, reply, first, onClear }: Omit<RowProps, 'task'> & { onClear: () => void }) {
  const c = usePalette();
  const [open, setOpen] = useState(false);
  const onToggle = () => setOpen((v) => !v);
  const when = assistantOwedWhen(p);
  const card = reply?.type === 'action' ? reply : undefined;
  return <InboxLine first={first} title={p.who ?? p.title} row={row} control={{ open, onToggle }}
    body={<>{p.title}{when ? <>{' · '}<Text style={[styles.when, { color: c.warn }]}>{when}</Text></> : null}</>}
    below={<View style={styles.actions}>
      {card ? <Button {...inLine(m.assistant_owed_charge(), p.title)} selected={open} onPress={() => { haptic.selection(); onToggle(); }} /> : null}
      <Button {...inLine(m.assistant_owed_arrived(), p.title)} onPress={onClear} />
    </View>}
    detail={<OwedDetail server={server} pending={p} card={card} handlers={handlers} />} />;
}

/** O que a pessoa disse e a cobrança, já num campo editável. */
function OwedDetail({ server, pending: p, card, handlers }: {
  server: Server; pending: AssistantPending; card?: Extract<AssistantCard, { type: 'action' }>; handlers: InboxHandlers;
}) {
  const c = usePalette();
  const [focused, setFocused] = useState(false);
  // O texto escrito para uma cobrança que já trocou não vai no lugar da nova.
  const written = useInbox((s) => { const w = s.written[writtenKey(server.id, p.id)]; return w && w.reply === card?.id ? w.text : undefined; });
  const draft = card ? assistantDraftText(card) : null;
  const text = written ?? draft ?? '';
  const label = m.assistant_owed_to({ who: p.who ?? p.title, source: handlers.suggestion.sourceName(p.source) });
  return <View style={styles.detail}>
    <PendingOrigin pending={p} sourceName={handlers.suggestion.sourceName} />
    {card ? <>
      <Text style={[styles.body, { color: c.sub }]}>{label}</Text>
      {draft === null ? <Text selectable style={[styles.draft, { backgroundColor: c.canvas, color: c.ink }]}>{card.preview}</Text>
        : <TextInput multiline value={text} onChangeText={(next) => writeAnswer(server.id, p.id, { text: next, reply: card.id })}
          onFocus={() => setFocused(true)} onBlur={() => setFocused(false)} accessibilityLabel={label}
          style={[styles.draft, styles.input, { backgroundColor: c.canvas, borderColor: focused ? c.acc : c.line2, color: c.ink }]} />}
    </> : null}
    <View style={styles.actions}>
      {card ? <Button kind="primary" {...inLine(m.assistant_inbox_send_one(), p.title)} disabled={draft !== null && !text.trim()}
        onPress={() => sendCharge(server, p, card)} /> : null}
      <Button kind="ghost" {...inLine(m.assistant_pending_remind(), p.title)} onPress={() => queueInbox(server.id, 'snooze', [snoozeItem(server, p)])} />
    </View>
  </View>;
}

function SingleCard(props: RowProps & { onClear: () => void }) {
  const c = usePalette();
  return <View style={[styles.card, { backgroundColor: c.s1, borderColor: c.line }]}><SingleRow {...props} first /></View>;
}

/** "Decidir um por um": as respostas possíveis, a tarefa ou a conversa, e sempre o "Já resolvi". `lead`: na peça, a pergunta aparece pela sessão
 * que a fez, com a primeira resposta no destaque. */
export function SingleRow({ server, pending: p, row, reply, task: card, handlers, first, lead, onClear }: RowProps & { lead?: boolean; onClear: () => void }) {
  const task = taskOf(card);
  const launchError = useLaunchError(task);
  const answers = p.ask?.answers ?? [];
  const session = p.ask?.session ?? p.session;
  const machine = useSessionMachine(lead ? p.ask?.session : undefined, server.id);
  const title = lead && p.ask ? splitSessionRef(p.ask.session).name : p.title;
  return <InboxLine first={first} title={title} tag={machine} body={p.ask?.question} note={p.ask ? undefined : p.why} row={row}
    error={launchError}
    below={<View style={styles.actions}>
      {answers.map((answer, i) => <Button key={`${i}:${answer}`} {...inLine(answer, title)} kind={lead && !i ? 'primary' : 'plain'}
        onPress={() => queueInbox(server.id, 'answers', [answerItem(server, p, answer)])} />)}
      {task ? <StartButton server={server} task={task} title={title} handlers={handlers} />
        : session && !answers.length ? <Button {...inLine(m.assistant_inbox_open_session(), title)} onPress={() => handlers.onOpenSession(session)} /> : null}
      <Button {...inLine(m.assistant_pending_done(), title)} onPress={onClear} />
    </View>}
    detail={<PendingDetail server={server} pending={p} title={title} row={row} handlers={handlers} reply={reply} task={card} inRow={['start', 'done']} answers={!!p.ask} />} />;
}

type PrRead = 'loading' | { detail: ReviewDetail } | { error: string };
const detailOf = (read: PrRead | undefined) => (read && read !== 'loading' && 'detail' in read ? read.detail : null);

/** Os PRs: cada um é lido agora no provedor, e o merge é sempre um por um. */
function PrGroup({ server, prs, rowOf, linked, handlers, onClear, open, onToggle }: {
  server: Server; prs: readonly AssistantPending[]; rowOf: (p: AssistantPending) => InboxRow | undefined; linked: (p: AssistantPending) => LinkedCards; handlers: InboxHandlers;
  onClear: (p: AssistantPending) => void; open: boolean; onToggle: () => void;
}) {
  const { theme } = useUnistyles();
  // Pelo link: a pendência que passa a apontar outro PR não herda a leitura do anterior.
  const [reads, setReads] = useState<Record<string, PrRead>>({});
  const readOf = (p: AssistantPending): PrRead | undefined => reads[p.link!];
  // `quiet`: a linha fica como está até a resposta chegar. `merged`: a leitura logo depois de tentar o merge.
  const read = useCallback(async (p: AssistantPending, how?: 'quiet' | 'merged') => {
    const target = assistantPendingPr(p);
    if (!target) return;
    const put = (next: PrRead) => setReads((r) => ({ ...r, [p.link!]: next }));
    if (how !== 'quiet') put('loading');
    try {
      const detail = await getReviewForServer(server, target);
      put({ detail });
      // Se o PR segue pronto, a recusa que acabou de chegar é a única a dizer por que não mesclou: ela sai na leitura seguinte.
      if (how !== 'merged' || !canMergeReview(detail)) forgetMergeError(server.id, p.id);
    } catch (e) {
      // A releitura automática que falha não tira da tela o que já foi lido; a falha fica no diário do `apiFetch`.
      setReads((r) => how === 'quiet' && detailOf(r[p.link!]) ? r : { ...r, [p.link!]: { error: errorText(e) } });
    }
  }, [server]);
  useEffect(() => { for (const p of prs) if (!reads[p.link!]) void read(p); }, [prs, reads, read]);
  // O botão de mesclar aparece sozinho quando o PR se resolve, também depois de um CI refeito. A leitura que falhou entra junto.
  const pending = prs.filter((p) => {
    if (mergeFailed(rowOf(p))) return true;
    const state = readOf(p);
    const detail = detailOf(state);
    return detail ? detail.state === 'open' && !canMergeReview(detail) : !!state && state !== 'loading';
  });
  const pendingRef = useRef(pending);
  pendingRef.current = pending;
  const waits = pending.length > 0;
  useEffect(() => {
    if (!waits) return;
    const timer = setInterval(() => {
      if (AppState.currentState === 'active') for (const p of pendingRef.current) void read(p, 'quiet');
    }, PR_RECHECK_MS);
    return () => clearInterval(timer);
  }, [waits, read]);
  const states = prs.map((p) => readOf(p) ?? 'loading');
  const ready = states.map(detailOf).filter((detail) => detail && canMergeReview(detail)).length;
  const hint = states.includes('loading') ? m.assistant_inbox_prs_checking()
    : ready === 0 ? m.assistant_inbox_prs_none() : counted(ready, m.assistant_inbox_prs_ready_one, m.assistant_inbox_prs_ready_many);
  return <Group open={open} onToggle={onToggle} icon="GitMerge" tint={theme.tokens.accent.base} hint={hint}
    title={counted(prs.length, m.assistant_inbox_prs_one, m.assistant_inbox_prs_many)}>
    {prs.map((p, i) => <PrRow key={p.id} server={server} pending={p} read={states[i]} row={rowOf(p)} handlers={handlers} {...linked(p)}
      onRetry={() => void read(p)} onMerged={() => void read(p, 'merged')} onClear={() => onClear(p)} />)}
  </Group>;
}

function PrRow({ server, pending: p, read, row, handlers, reply, task, onRetry, onMerged, onClear }: LinkedCards & {
  server: Server; pending: AssistantPending; read: PrRead; row?: InboxRow; handlers: InboxHandlers; onRetry: () => void; onMerged: () => void; onClear: () => void;
}) {
  // O link confirmado: a pergunta aberta para um PR não vale para o que entrou no lugar dele.
  const [asked, setAsked] = useState<string | null>(null);
  const confirming = asked === p.link;
  const detail = detailOf(read);
  const ready = !!detail && canMergeReview(detail);
  const closed = !!detail && detail.state !== 'open';
  const merge = () => {
    const target = assistantPendingPr(p);
    setAsked(null);
    // Sem confirmação o merge pode ter acontecido: o PR relido diz.
    if (target) void mergeInboxPr(server, p, target).finally(onMerged);
  };
  return <InboxLine title={p.title} row={row} error={read !== 'loading' && 'error' in read ? read.error : undefined}
    body={!detail ? read === 'loading' ? m.assistant_inbox_prs_checking() : undefined
      : closed ? m.assistant_inbox_pr_done() : ready ? mergeFailed(row) ? undefined : m.native_review_ready() : reviewBlockedText(detail)}
    action={closed ? <Button {...inLine(m.assistant_inbox_clear_one(), p.title)} onPress={onClear} />
      : ready ? confirming ? null : <Button {...inLine(m.assistant_inbox_merge(), p.title)} onPress={() => setAsked(p.link)} />
      : read !== 'loading' && 'error' in read ? <Button {...inLine(m.assistant_retry(), p.title)} onPress={onRetry} /> : null}
    below={confirming && ready && detail ? <View style={styles.confirm} accessibilityLiveRegion="polite">
      <Text style={styles.confirmText}>{m.assistant_inbox_merge_confirm({ branch: detail.target })}</Text>
      <View style={[styles.actions, styles.end]}>
        <Button kind="ghost" label={m.comum_cancelar()} onPress={() => setAsked(null)} />
        <Button kind="primary" {...inLine(m.assistant_inbox_merge(), p.title)} onPress={merge} />
      </View>
    </View> : null}
    detail={<PendingDetail server={server} pending={p} title={p.title} row={row} handlers={handlers} reply={reply} task={task} />} />;
}

const styles = StyleSheet.create((theme) => ({
  wrap: { flex: 1, paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[3] },
  header: { gap: theme.base.space[2], paddingBottom: theme.base.space[3] },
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
  lineTexts: { gap: theme.base.space[0.5] },
  groupTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  line: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], gap: theme.base.space[2] },
  lineHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  lineTag: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.normal },
  lineTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  body: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  when: { fontWeight: theme.base.weight.medium },
  progress: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  error: { fontSize: theme.base.text.xs },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  end: { justifyContent: 'flex-end' },
  detail: { gap: theme.base.space[2], paddingTop: theme.base.space[1] },
  tag: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  quoteText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  draft: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary, borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  input: { borderWidth: 1, minHeight: 88, textAlignVertical: 'top' },
  other: { gap: theme.base.space[2], paddingTop: theme.base.space[2] },
  confirm: { gap: theme.base.space[2] },
  confirmText: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
}));
