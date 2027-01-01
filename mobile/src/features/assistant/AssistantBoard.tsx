import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AccessibilityInfo, Platform, View, useWindowDimensions } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useShallow } from 'zustand/react/shallow';
import {
  agendaLeft, agendaWhen, assistantDraftText, cutText, isAssistantCardExpired, isAssistantCardSuperseded, listKeptPresentations, moveLookPiece, plainMarkdown, shownLookPieces, waitsForUser,
  type AggSession, type AssistantAgendaEvent, type AssistantCard, type AssistantInboxGroup, type AssistantLook, type AssistantLookPieceId, type AssistantLookView, type AssistantMessage, type AssistantPending,
  type Server,
} from '@hangar/core';
import { router } from 'expo-router';
import { pageFromParams, pageScreenHref } from '../../chat/tools/pageRoute';
import { openTextLink } from '../../chat/openTextLink';
import { haptic } from '../../ui/haptics';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { openSession } from '../worktrees/worktreeUi';
import { withAlpha } from '../config/colors';
import { useVoiceOrbShown, VoiceOrbSlot } from '../voice/VoiceOrbSlot';
import { useAgenda, type AgendaRead } from './agenda';
import { AssistantCharacter, LookImage } from './AssistantCharacter';
import { Button, PiecePalette } from './AssistantPageParts';
import { AgendaRow, Balloon, LookNotice, PlainRow, type PieceContent } from './BoardParts';
import { doneTitle } from './DoneCard';
import { useInbox, type Decided } from './inbox';
import { changeAssistantLook, fixAssistantLook, retryAssistantLook, useLookApi } from './look';
import { LookChangeNote } from './LookChangeNote';
import { useLookPalette } from './lookPalette';
import { counted, hhmm, useAssistantLive, useAssistantSnapshot } from './model';
import { useLatestRead, type BatchDismissResult } from './OpenCardsList';
import { AskRow, inLine, InboxLine, OwedRow, PendingDetail, SingleRow, StaleRow, usePendingInbox, type InboxHandlers, type RowProps } from './PendingInbox';
import { PieceList } from './PieceList';
import { sessionTarget } from './suggestion';
import { SuggestionIdentities } from './SuggestionCard';
import * as m from '@hangar/core/src/paraglide/messages';

/** O nome de cada peça, na tela e na folha Aparência. */
export const PIECE_NAMES: Record<AssistantLookPieceId, () => string> = {
  needs_you: m.assistant_board_needs_you, to_open: m.assistant_board_to_open, reply: m.assistant_board_reply, agenda: m.assistant_board_agenda,
};
const PIECE_EMPTY: Record<AssistantLookPieceId, () => string> = {
  needs_you: m.assistant_board_needs_you_empty, to_open: m.assistant_board_to_open_empty, reply: m.assistant_board_reply_empty, agenda: m.assistant_board_agenda_empty,
};
/** O que enche uma peça; sem `empty`, vale o dela em `PIECE_EMPTY`. */
type PieceFill = Omit<PieceContent, 'id' | 'title' | 'empty'> & { empty?: string };
/** A peça que mostra cada grupo de "Esperando você". */
const PIECE_OF: Record<AssistantInboxGroup, AssistantLookPieceId> = {
  asks: 'needs_you', singles: 'needs_you', owed: 'needs_you', stale: 'needs_you', prs: 'to_open', replies: 'reply',
};
const NO_DECIDED: Record<string, Decided> = {};
const sessionKey = (serverId: string, name: string) => `${serverId}::${name}`;
/** Guardada não some depois de vista: ficam as mais novas, e as outras se abrem de dentro de qualquer uma. */
const PRESENTATIONS_SHOWN = 5;
const SPOKEN_MAX = 220;
const NOTE_MAX = 160;
/** Com a letra deste tamanho, o balão ao lado do personagem fica estreito demais para se ler. */
const LARGE_FONT = 1.3;
const brief = (markdown: string, max: number) => cutText(plainMarkdown(markdown), max);

/** As sessões de todas as máquinas da pessoa que esperam uma resposta dela. */
const waiting = (rows: readonly AggSession[]) => rows.filter((s) => waitsForUser(s) && !s.serverInvite && !s.outside && !s.hidden_from_list);

function usePresentations(server: Server, active: boolean) {
  const { value: list, error, load } = useLatestRead(useCallback(() => listKeptPresentations(server), [server]));
  useEffect(() => { if (active) void load(); }, [active, load]);
  return { list, error, load };
}

/** A tela do Assistente por peças: o personagem com o balão em cima e o que espera a pessoa embaixo. `active`: à vista, sem folha por cima. */
export function AssistantBoard({ server, look, view, lookError, running, offline, lookUndos, active, handlers, onBatchDismissed, onTalk, onConnect }: {
  server: Server; look: AssistantLook; view: AssistantLookView; lookError: string; running: boolean;
  /** A máquina do Assistente não responde: o balão diz qual é. */
  offline: boolean;
  /** O Desfazer da aparência de cada mensagem que o oferece (`messageUndos`). */
  lookUndos: ReadonlyMap<string, string>;
  active: boolean; handlers: InboxHandlers; onBatchDismissed: (result: BatchDismissResult) => void;
  /** Abre a conversa; com um cartão, nele. */
  onTalk: (cardId?: string) => void;
  /** Abre as integrações da máquina do Assistente. */
  onConnect: () => void;
}) {
  const api = useLookApi(server.id);
  const shown = shownLookPieces(look.pieces, api);
  const inbox = usePendingInbox(server, onBatchDismissed, active, (group) => shown.some((p) => p.id === PIECE_OF[group]));
  const { asks, singles, owed, stale, replies, prs, rowOf, linked, clear, ready, error, load } = inbox;
  const presentations = usePresentations(server, active);
  const agenda = useAgenda(server, active && shown.some((p) => p.id === 'agenda'));
  const identities = useContext(SuggestionIdentities);
  const rows = useSessions(useShallow((s) => waiting(listedRows(s.rows))));
  // Máquina sem resposta não prova que nada espera a pessoa. A de convite fica fora, como as sessões dela.
  const reached = useSessions((s) => {
    const own = s.byServer.filter((b) => !b.server.invite);
    return own.some((b) => b.error) ? 'missing' : own.some((b) => !b.loaded) ? 'loading' : 'all';
  });
  const decided = useInbox((s) => s.decided[server.id]) ?? NO_DECIDED;
  const sessions = useMemo(() => {
    const keyOf = (ref: string | null) => {
      const to = ref ? sessionTarget(ref, server.id, server.id, identities) : null;
      return to ? sessionKey(to.serverId, to.name) : '';
    };
    // A que uma pendência já pergunta aparece uma vez só, com os botões de resposta.
    const asked = new Set([...asks, ...singles, ...owed, ...stale].map((p) => keyOf(p.ask?.session ?? p.session)));
    // A que a pessoa já decidiu aqui some só enquanto está parada no ponto que ela viu.
    const seen = Object.values(decided).flatMap((d) => d.seen.filter((s) => sessionKey(s.serverId, s.name) === keyOf(d.session)));
    return rows.filter((s) => !asked.has(sessionKey(s.serverId, s.name))
      && !seen.some((x) => x.serverId === s.serverId && x.name === s.name && x.question === s.question && x.last_activity === s.last_activity));
  }, [rows, asks, singles, owed, stale, decided, server.id, identities]);

  const of = (p: AssistantPending) => ({ server, pending: p, row: rowOf(p), handlers, ...linked(p) });
  const retryInbox = () => void load(true);
  const needsYou = firstBare([
    ...sessions.map((s) => (first: boolean) => <PlainRow key={`session:${s.serverId}:${s.name}`} first={first} title={s.label || s.name} tag={s.serverLabel}
      body={brief(s.question || s.owner_ask?.reason || s.last_reply || '', NOTE_MAX) || m.assistant_board_session_waiting()} action={m.assistant_board_open()}
      onPress={() => openSession(s.serverId, s.name)} />),
    ...asks.map((p) => (first: boolean) => <AskRow key={p.id} {...of(p)} first={first} lead />),
    ...singles.map((p) => (first: boolean) => <SingleRow key={p.id} {...of(p)} first={first} lead onClear={() => clear([p])} />),
    ...owed.map((p) => (first: boolean) => <OwedRow key={p.id} {...of(p)} first={first} onClear={() => clear([p])} />),
    ...stale.map((p) => (first: boolean) => <StaleRow key={p.id} {...of(p)} first={first} onClear={() => clear([p])} />),
  ]);
  const waits = needsYou.length;
  const known = ready && (waits > 0 || reached !== 'loading');
  const content: Record<AssistantLookPieceId, PieceFill> = {
    needs_you: { ready: known, error, onRetry: retryInbox, rows: needsYou },
    to_open: {
      ready: ready && !!presentations.list, error: [...new Set([error, presentations.error])].filter(Boolean).join(' '),
      onRetry: () => { retryInbox(); void presentations.load(true); }, rows: firstBare([
        ...prs.map((p) => (first: boolean) => <InboxLine key={p.id} first={first} title={p.title} note={p.why} row={rowOf(p)}
          action={<Button kind="primary" {...inLine(m.assistant_board_open(), p.title)} onPress={() => openTextLink(p.link!)} />}
          detail={<PendingDetail title={p.title} {...of(p)} />} />),
        ...(presentations.list ?? []).slice(0, PRESENTATIONS_SHOWN).map((x) => (first: boolean) => <PlainRow key={`page:${x.id}`} first={first} title={x.title} body={x.session}
          action={m.assistant_board_open()} onPress={() => router.push(pageScreenHref(server.id, x.session || '-',
            pageFromParams({ id: x.id, title: x.title, deck: x.id })!) as never)} />),
      ]),
    },
    reply: { ready, error, onRetry: retryInbox, rows: firstBare(replies.map((p) => (first: boolean) => <WrittenReplyRow key={p.id} {...of(p)} first={first} />)) },
    agenda: agendaFill(agenda, onConnect),
  };
  const stopped = sessions.length + asks.length + singles.filter((p) => p.ask).length;
  const { last, answer, card, undo, lastUndo } = useSpoken(server.id, lookUndos);
  const reading = useAssistantLive((s) => s.byServer[server.id]?.reading ?? null);
  const news = [card ? cardText(card) : '', answer ? spoken(answer) : ''].filter(Boolean).join('\n');
  // A fala que chegou fica à frente do resumo até a conta do que espera mudar.
  const counting = useRef({ news, waits });
  if (counting.current.news !== news) counting.current = { news, waits };
  const moved = !!waits && counting.current.waits !== waits;
  const summary = stopped ? counted(stopped, m.assistant_board_sessions_one, m.assistant_board_sessions_many)
    : waits ? counted(waits, m.assistant_board_waits_one, m.assistant_board_waits_many)
    : last ? spoken(last) : !known ? m.assistant_loading() : reached === 'missing' ? m.assistant_board_unknown() : m.assistant_inbox_empty();
  const resting = !offline && !running;
  // O Desfazer acompanha a fala mostrada, também a última de antes de a tela abrir.
  const change = !resting ? undefined : news ? undo : stopped || waits ? undefined : lastUndo;
  const balloon = offline ? m.assistant_board_offline({ machine: server.label })
    : running ? (reading ? m.assistant_board_reading({ names: reading }) : m.assistant_board_working())
    : !news ? summary : moved ? `${summary}\n${news}` : news;
  // No Android quem fala é a região viva do próprio balão. Com a tela coberta, a fala espera ela voltar.
  const announced = useRef('');
  useEffect(() => {
    if (Platform.OS !== 'ios' || !active || news === announced.current) return;
    announced.current = news;
    if (news) AccessibilityInfo.announceForAccessibility(news);
  }, [active, news]);

  const move = (id: string, to: number) => changeAssistantLook(server, `place:${id}`, (l) => ({ pieces: moveLookPiece(l.pieces, id, to, api) }));
  return <BoardFrame server={server} look={look} active={active} balloon={balloon} onTalk={() => onTalk(card?.id)}
    change={change ? <LookChangeNote server={server} undo={change} current={view.undo} /> : null}
    notices={<LookNotices server={server} view={view} error={lookError} />}
    pieces={shown.map((p): PieceContent => ({ id: p.id, title: PIECE_NAMES[p.id](), empty: p.id === 'needs_you' && reached === 'missing' ? m.assistant_board_unknown() : PIECE_EMPTY[p.id](), ...content[p.id] }))} onMove={move} />;
}

/** A última aparência conhecida com a máquina do Assistente fora do ar: nenhuma peça tem o que mostrar, e cada uma diz por quê. */
export function OfflineBoard({ server, look, onRetry }: { server: Server; look: AssistantLook; onRetry: () => void }) {
  const text = m.assistant_board_offline({ machine: server.label });
  const api = useLookApi(server.id);
  return <BoardFrame server={server} look={look} active balloon={text} onMove={null}
    notices={<LookNotice action={m.assistant_retry()} onPress={onRetry} />}
    pieces={shownLookPieces(look.pieces, api).map((p) => ({ id: p.id, title: PIECE_NAMES[p.id](), empty: m.assistant_board_unknown(), rows: [], ready: true, error: '', onRetry }))} />;
}

/** O fundo, o personagem com o balão e as peças, tudo nas cores da Aparência. */
function BoardFrame({ server, look, active, balloon, change, notices, pieces, onTalk, onMove }: {
  server: Server; look: AssistantLook; active: boolean; balloon: string; change?: ReactNode; notices: ReactNode; pieces: readonly PieceContent[];
  onTalk?: () => void; onMove: ((id: string, to: number) => void) | null;
}) {
  const palette = useLookPalette(look);
  const call = useVoiceOrbShown();
  const stacked = useWindowDimensions().fontScale >= LARGE_FONT;
  const character = useImageTry(look.character);
  const background = useImageTry(look.background ?? '');
  const failed = character.failed || background.failed;
  return <PiecePalette.Provider value={palette}>
    <View style={styles.fill}>
      <View pointerEvents="none" style={[StyleSheet.absoluteFillObject, { backgroundColor: withAlpha(look.accent, 0.07) }]} />
      {look.background && !background.failed ? <LookImage key={background.attempt} server={server} image={`own:${look.background}`} fit="cover" style={StyleSheet.absoluteFillObject} onError={background.onFailed} /> : null}
      {/* Fora da lista: rolar não leva os botões da chamada. */}
      {call ? <VoiceOrbSlot /> : null}
      <PieceList pieces={pieces} onMove={onMove} header={(seen) => <>
        <View style={[styles.hero, stacked && !call ? styles.stacked : null]}>
          {call ? null : <AssistantCharacter server={server} look={look} active={active && seen} failed={character.failed} attempt={character.attempt} onFailed={character.onFailed} />}
          <View style={stacked && !call ? styles.under : [styles.beside, call ? null : styles.lowered]}><Balloon text={balloon} onPress={onTalk} />{change}</View>
        </View>
        {failed ? <LookNotice text={m.assistant_look_image_failed()} failed action={m.assistant_retry()} a11yLabel={m.assistant_look_image_retry()}
          onPress={() => { character.retry(); background.retry(); }} /> : null}
        {notices}
      </>} />
    </View>
  </PiecePalette.Provider>;
}

/** O arquivo quebrado e o que não gravou, com a saída de cada um. */
export function LookNotices({ server, view, error }: { server: Server; view: AssistantLookView; error: string }) {
  return <>
    {view.error ? <LookNotice text={m.assistant_look_broken({ line: view.error.line, reason: view.error.message })} action={m.assistant_look_restore()}
      onPress={() => { haptic.selection(); fixAssistantLook(server); }} /> : null}
    {error ? <LookNotice text={m.assistant_look_failed({ error })} failed action={m.assistant_retry()} a11yLabel={m.assistant_look_retry()}
      onPress={() => retryAssistantLook(server)} /> : null}
  </>;
}

/** Só a primeira linha da peça vem sem o fio em cima. */
const firstBare = (rows: readonly ((first: boolean) => ReactNode)[]) => rows.map((row, i) => row(i === 0));

function whenText(event: AssistantAgendaEvent): string {
  const when = agendaWhen(event, Date.now());
  return when === 'all_day' ? m.assistant_board_agenda_all_day()
    : 'until' in when ? m.assistant_board_agenda_until({ time: hhmm(new Date(when.until)) }) : hhmm(new Date(when.from));
}

/** A Agenda: só se lê, e o que já terminou não aparece. */
function agendaFill({ agenda, error, load, expectChange }: AgendaRead, onConnect: () => void): PieceFill {
  const state = agenda?.state;
  const leave = (go: () => void) => () => { haptic.selection(); expectChange(); go(); };
  return {
    ready: !!agenda, error, onRetry: () => void load(true), uncounted: true,
    rows: !agenda ? [] : firstBare(agendaLeft(agenda.events, Date.now()).map((e) => (first: boolean) => <AgendaRow key={e.id} first={first}
      time={whenText(e)} title={e.title ?? m.assistant_board_agenda_untitled()} />)),
    ...(state === 'missing' ? { empty: m.assistant_board_agenda_missing(), action: { label: m.assistant_board_agenda_connect(), onPress: leave(onConnect) } }
      : state === 'excluded' ? { empty: m.assistant_board_agenda_excluded(), action: { label: m.assistant_board_agenda_settings(), onPress: leave(() => router.push('/config/assistant' as never)) } }
      : agenda?.events.length ? { empty: m.assistant_board_agenda_done() } : {}),
  };
}

/** A mensagem sem resposta: "Ver" mostra o rascunho, e o Enviar fica ao lado dele. */
function WrittenReplyRow({ first, ...props }: RowProps) {
  const { pending: p, row, handlers } = props;
  const [open, setOpen] = useState(false);
  const onToggle = () => setOpen((v) => !v);
  const title = p.who ?? p.title;
  return <InboxLine first={first} title={title} tag={handlers.suggestion.sourceName(p.source)} body={p.who ? p.title : undefined} row={row} control={{ open, onToggle }}
    action={<Button kind="primary" {...inLine(m.assistant_board_see(), title)} selected={open} onPress={() => { haptic.selection(); onToggle(); }} />}
    detail={<PendingDetail {...props} title={title} />} />;
}

/** A mensagem em texto curto; a da ação que ele fez (ou tentou), no idioma da tela e com o motivo. */
const spoken = ({ done, text }: AssistantMessage) => cutText(done
  ? [doneTitle(done).join(''), done.failed ?? done.uncertain ?? done.note].filter(Boolean).join(': ') : plainMarkdown(text), SPOKEN_MAX);
const cardText = (card: AssistantCard) => (card.type === 'task' ? m.assistant_board_card_task({ title: card.title })
  : m.assistant_board_card_action({ text: brief(assistantDraftText(card) ?? card.preview, NOTE_MAX) }));
const isWaiting = (card: AssistantCard | null): card is AssistantCard => card?.state === 'open' && !isAssistantCardExpired(card) && !isAssistantCardSuperseded(card);

/** `last`: a última fala do Assistente. `answer` e `card`: o que chegou com a tela aberta, depois do último envio. O aviso do sistema (rodada que
 * falhou, ação feita) só conta depois de um envio: é a resposta dele, e o "Nada novo." só quando nada mais respondeu. O da aparência
 * que mudou conta sempre: a mudança pela voz não tem envio. `undo` e `lastUndo`: o Desfazer do que chegou e o da última fala. */
function useSpoken(serverId: string, lookUndos: ReadonlyMap<string, string>): { last?: AssistantMessage; answer?: AssistantMessage; card?: AssistantCard; undo?: string; lastUndo?: string } {
  const messages = useAssistantSnapshot((s) => s.chats[serverId]?.messages);
  const opened = useRef<string | null | undefined>(undefined);
  if (messages && opened.current === undefined) opened.current = messages.at(-1)?.id ?? null;
  return useMemo(() => {
    if (!messages) return {};
    const from = messages.findIndex((x) => x.id === opened.current);
    const sent = messages.findLastIndex((x) => x.kind === 'owner');
    const heard = messages.slice(Math.max(from, sent) + 1);
    const asked = sent >= 0 && sent >= from;
    const last = messages.findLast((x) => x.kind === 'assistant' && !!x.text);
    return {
      last,
      answer: heard.findLast((x) => !!x.text && (x.kind === 'assistant' || ((asked || x.look_undo) && x.kind === 'system')))
        ?? (asked ? heard.findLast((x) => !!x.text && x.kind === 'quiet') : undefined),
      card: heard.map((x) => x.card).findLast(isWaiting),
      undo: heard.map((x) => lookUndos.get(x.id)).findLast((x) => !!x),
      lastUndo: last && lookUndos.get(last.id),
    };
  }, [messages, lookUndos]);
}

/** A imagem que falhou: a falha vale para aquele arquivo, e tentar de novo monta outra. */
function useImageTry(name: string) {
  const [failure, setFailure] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const failed = !!name && failure === name;
  return { failed, attempt, onFailed: () => setFailure(name), retry: () => { if (failed) { setFailure(null); setAttempt((n) => n + 1); } } };
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  hero: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[1.5], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[2] },
  stacked: { flexDirection: 'column', alignItems: 'center' },
  beside: { flex: 1, minWidth: 0 },
  // A fala na altura do rosto.
  lowered: { paddingTop: theme.base.space[6] },
  under: { alignSelf: 'stretch' },
}));
