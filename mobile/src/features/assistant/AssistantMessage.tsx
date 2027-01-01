import { memo, useCallback, useEffect, useMemo, useState } from 'react';
import { Alert, Pressable, Text, TextInput, View } from 'react-native';
import Animated, {
  cancelAnimation, Easing, FadeIn, useAnimatedStyle, useReducedMotion, useSharedValue, withDelay, withRepeat, withSequence, withTiming,
  type EntryExitAnimationFunction,
} from 'react-native-reanimated';
import Svg, { Path } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import {
  assistantDraftText, assistantFilteredText, assistantPendingPill, assistantPendingStatus, assistantUploadUrlNative, fileAuthHeader,
  groupAssistantPendings, hangarPreviewParts, hasCardLinks, isAssistantCardExpired, isAssistantCardSuperseded, splitCardLinks, type AssistantCard, type AssistantFiltered, type AssistantMessage,
  type AssistantMessagePiece as MessagePiece, type AssistantPending, type AssistantPendingPill, type AssistantPendingSection, type AssistantRound,
  type AssistantIntegrationLogo, type AssistantRoundStep, type AssistantRoundStepApp,
} from '@hangar/core';
import { AssistantBubble, mkMarkdownStyle, mkMutedMarkdownStyle } from '../../chat/AssistantBubble';
import { MentionInlineBody } from '../../chat/SessionMentionSuggest';
import { UserBubble } from '../../chat/UserBubble';
import { AttachmentGallery, splitUploaded, uploadedMedia } from '../../chat/AttachmentGallery';
import { useRouteBase } from '../../net/routeBase';
import { useServers } from '../../stores/servers';
import { BubbleActions } from '../../chat/BubbleActions';
import { openTextLink } from '../../chat/openTextLink';
import { superficie } from '../../theme/superficie';
import { Pill } from '../config/PageHeader';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Icon, type IconName } from '../../ui/Icon';
import { ASSISTANT_GLOW } from './AssistantMark';
import { AppLogo } from './AssistantApps';
import { DoneCard } from './DoneCard';
import { HelpCard, isHelpCreate } from './HelpCard';
import { Button, Disclosure, usePalette } from './AssistantPageParts';
import { hhmm } from './model';
import { pendingWhen } from './page';
import { LaunchBlock, SuggestionCard, launchCard, type SuggestionHandlers } from './SuggestionCard';
import { cardSends, useSuggestionState } from './suggestionState';
import * as m from '@hangar/core/src/paraglide/messages';

export type RoundView = AssistantRound | 'loading' | 'gone' | { error: string };
export interface CardHandlers {
  busy: ReadonlySet<string>;
  onHide: (card: AssistantCard) => void;
  onApprove: (card: AssistantCard) => void;
  /** A frase de abertura dos cartões de tarefa; sem ela (animação das novidades) o cartão só mostra o estado. */
  suggestion?: SuggestionHandlers;
  /** Abre a sessão que o cartão de tarefa abriu (`card.session`). */
  onOpenSession: (card: AssistantCard) => void;
  /** Abre uma sessão pelo nome (`nome` ou `servidor::nome`): o "Abrir sessão" do registro de ação. */
  onOpenRef?: (session: string) => void;
  /** As ações das pendências; sem elas (animação das novidades) as linhas só mostram o estado. */
  pending?: PendingHandlers;
}
export type PendingAction = 'resolve' | 'week' | 'tomorrow' | 'mute';
export interface PendingHandlers {
  /** `busy` de `CardHandlers` com a pendência em curso, pela chave `pendingBusyKey`. */
  onAction: (pending: AssistantPending, action: PendingAction) => void;
  /** Grava o texto novo da resposta (e o título da PM do Help); `true` quando a máquina aceitou. */
  onEditCard: (card: AssistantCard, text: string, title?: string) => Promise<boolean>;
  onOpenSession: (session: string) => void;
  sourceName: (source: string) => string;
}
export const pendingBusyKey = (id: string) => `pending:${id}`;
type Markdown = ReturnType<typeof mkMarkdownStyle>;
type Theme = ReturnType<typeof useUnistyles>['theme'];
const NO_CARDS: ReadonlyMap<string, AssistantCard> = new Map();
const NO_PENDINGS: readonly AssistantPending[] = [];
const PENDING_SECTION: Record<AssistantPendingSection, () => string> = {
  waiting: m.assistant_pending_section_waiting, promised: m.assistant_pending_section_promised, owed: m.assistant_pending_section_owed,
  hangar: m.assistant_pending_section_hangar,
};
const pendingStatus = (p: AssistantPending) => assistantPendingStatus(p, (at) => pendingWhen(at));

// A lista é invertida (o fim da conversa embaixo): dentro da célula o eixo Y está virado, então o
// deslocamento negativo começa abaixo do lugar e sobe, e o positivo começa acima e desce.
// Com reduzir movimento fica só o esmaecer.
export const enterUp = (delay: number, { distance = -14, duration = 450, slide = 500, curve = [0.2, 0.8, 0.2, 1] as readonly [number, number, number, number], reduced = false } = {}): EntryExitAnimationFunction => () => {
  'worklet';
  const easing = Easing.bezier(curve[0], curve[1], curve[2], curve[3]);
  return {
    initialValues: { opacity: 0, transform: [{ translateY: reduced ? 0 : distance }] },
    animations: {
      opacity: withDelay(delay, withTiming(1, { duration, easing })),
      transform: [{ translateY: withDelay(delay, withTiming(0, { duration: slide, easing })) }],
    },
  };
};

/** Memorizada: `cards` só chega à mensagem que cita cartão, e `pendings` traz só as pendências dela, na ordem da mensagem
 * (as outras recebem o vazio fixo), para a linha não redesenhar a cada mudança da conversa. */
export const MessageRow = memo(function MessageRow({ message, serverId, cards = NO_CARDS, pendings = NO_PENDINGS, cardCited, handlers, round, roundOpen, onRound }: {
  message: AssistantMessage; serverId: string; cards?: ReadonlyMap<string, AssistantCard>; pendings?: readonly AssistantPending[];
  cardCited: boolean; handlers: CardHandlers; round?: RoundView; roundOpen: boolean; onRound: (id: string) => void;
}) {
  const { theme } = useUnistyles();
  const ts = Date.parse(message.at) / 1000;
  if (message.done) return <View style={styles.item}><DoneCard message={message} done={message.done} ownerServerId={handlers.suggestion?.ownerServerId ?? serverId}
    onOpenSession={handlers.onOpenRef} /></View>;
  if (message.kind === 'quiet') {
    const id = message.round;
    return <View style={styles.quietWrap}>
      <Pressable onPress={id ? () => onRound(id) : undefined} disabled={!id} accessibilityRole={id ? 'button' : undefined}
        accessibilityState={id ? { expanded: roundOpen } : undefined} style={styles.quiet} hitSlop={8}>
        <Text style={styles.quietText}>{[m.assistant_quiet({ time: hhmm(new Date(message.at)) }), quietOpen(message.open_pendings),
          id ? (roundOpen ? m.assistant_quiet_hide() : m.assistant_quiet_show()) : ''].filter(Boolean).join(' · ')}</Text>
      </Pressable>
      {roundOpen ? <RoundCalls round={round} pendingsOpen={!!message.open_pendings} /> : null}
    </View>;
  }
  if (message.kind === 'owner') {
    const ownerBubble = message.mentions?.length
      ? <View style={styles.ownerBubbleWrap}>
          <View style={[styles.ownerMentionBubble, { backgroundColor: superficie(theme, 0.8) }]}>
            <MentionInlineBody text={message.text} mentions={message.mentions} serverId={serverId} onOpenSession={handlers.onOpenRef} />
          </View>
          <BubbleActions text={message.text} ts={ts} serverId={serverId} align="end" />
        </View>
      : <UserBubble text={message.text} serverId={serverId} ts={ts} />;
    return message.attachments?.length
      ? <OwnerMessage text={message.text} files={message.attachments} serverId={serverId} ts={ts} mentions={message.mentions} onOpenSession={handlers.onOpenRef} />
      : ownerBubble;
  }
  const card = message.card && !cardCited ? message.card : null;
  const extra = message.pendings?.length || message.filtered?.length
    ? <PendingBlock list={pendings} grouped={message.summary} filtered={message.filtered ?? []}
      cards={cards} handlers={handlers} />
    : null;
  const text = message.summary ? <SummaryCard text={message.text} cards={cards} handlers={handlers} ts={ts} serverId={serverId} extra={extra} />
    // Mensagem do dia com pendências: o texto e as linhas, no mesmo quadro do resumo, sem os grupos.
    : extra ? <View style={styles.rich}>
      <View style={styles.summary}>{message.text ? <RichText text={message.text} cards={cards} handlers={handlers} serverId={serverId} /> : null}{extra}</View>
      {message.text ? <BubbleActions text={message.text} ts={ts} serverId={serverId} /> : null}
    </View>
    : message.text
    ? hasCardLinks(message.text) ? <View style={styles.rich}>
        <RichText text={message.text} cards={cards} handlers={handlers} serverId={serverId} />
        <BubbleActions text={message.text} ts={ts} serverId={serverId} />
      </View>
      : <AssistantBubble text={message.text} serverId={serverId} ts={ts} />
    : null;
  return <View style={styles.item}>
    {text && message.kind === 'system' ? <View style={[styles.system, { borderColor: theme.tokens.status.warning }]}>{text}</View> : text}
    {card ? <CardView card={card} busy={handlers.busy.has(card.id)} handlers={handlers} serverId={serverId} /> : null}
    {((card && !(card.type === 'task' && card.state === 'hidden')) || extra) && !message.text ? <Text style={styles.time}>{hhmm(new Date(message.at))}</Text> : null}
  </View>;
});

// O anexo que o cofre apagou não volta (o nome é único): o 404 vale enquanto o app vive, sem perguntar de novo.
const expiredUploads = new Set<string>();
const probedUploads = new Set<string>();

/** Mensagem do dono com anexos: o texto na bolha de sempre e, embaixo, miniaturas que abrem no visor e cartões de arquivo,
 * como na conversa da sessão. Os anexos vêm do cofre do Assistente, não de uma sessão; o que ele já apagou vira um aviso. */
function OwnerMessage({ text, files, serverId, ts, mentions, onOpenSession }: {
  text: string; files: readonly string[]; serverId: string; ts: number;
  mentions?: AssistantMessage['mentions']; onOpenSession?: (target: string) => void;
}) {
  const { theme } = useUnistyles();
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  // Recalcula as URLs quando a rota do servidor muda (rede local ↔ Tailscale).
  useRouteBase(server);
  const headers = useMemo(() => (server ? fileAuthHeader(server) : undefined), [server]);
  const [, setExpiredCount] = useState(0);
  const markExpired = useCallback((f: string) => {
    expiredUploads.add(`${serverId}/${f}`);
    setExpiredCount((n) => n + 1);
  }, [serverId]);
  // A miniatura que falhou só é anexo expirado com um 404 do original: queda de rede continua falha comum, e a próxima
  // falha pergunta de novo.
  const probe = useCallback((f: string) => {
    const key = `${serverId}/${f}`;
    if (!server || probedUploads.has(key)) return;
    probedUploads.add(key);
    fetch(assistantUploadUrlNative(server, f), { method: 'HEAD', headers })
      .then((r) => { if (r.status === 404) markExpired(f); else if (!r.ok) probedUploads.delete(key); })
      .catch(() => { probedUploads.delete(key); });
  }, [server, serverId, headers, markExpired]);
  const expired = files.filter((f) => expiredUploads.has(`${serverId}/${f}`));
  const { videos, images, others } = splitUploaded(files.filter((f) => !expired.includes(f)));
  const url = (f: string, width?: number) => assistantUploadUrlNative(server!, f, width);
  return <View style={styles.owner}>
    {text ? (mentions?.length
      ? <View style={styles.ownerBubbleWrap}>
          <View style={[styles.ownerMentionBubble, { backgroundColor: superficie(theme, 0.8) }]}>
            <MentionInlineBody text={text} mentions={mentions} serverId={serverId} onOpenSession={onOpenSession} />
          </View>
          <BubbleActions text={text} ts={ts} serverId={serverId} align="end" />
        </View>
      : <UserBubble text={text} serverId={serverId} ts={ts} />) : null}
    {server ? <AttachmentGallery media={uploadedMedia(videos, images, url, headers)} files={others} url={url} headers={headers}
      thumbsStyle={styles.ownerThumbs} filesStyle={styles.ownerFiles} onMediaFailed={probe} onFileMissing={markExpired} /> : null}
    {expired.length ? <View style={styles.expiredRow}>
      {expired.map((f) => <View key={f} style={styles.expired} accessible accessibilityLabel={m.assistant_attachment_expired_label({ name: f })}>
        <Text style={styles.expiredText} numberOfLines={1}>{m.assistant_attachment_expired()}</Text>
      </View>)}
    </View> : null}
  </View>;
}

/** Mensagem com `summary: true`: o resumo da manhã, com o desenho no canto e a saudação em destaque. */
function SummaryCard({ text, cards, handlers, ts, serverId, extra }: {
  text: string; cards: ReadonlyMap<string, AssistantCard>; handlers: CardHandlers; ts: number; serverId: string; extra?: React.ReactNode;
}) {
  const { theme } = useUnistyles();
  const greeting = /^\s*\*\*(.+?)\*\*[ \t]*(?:\n|$)/.exec(text);
  const rest = greeting ? text.slice(greeting[0].length) : text;
  return <View style={styles.rich}>
    <View style={styles.summary} accessibilityLabel={m.assistant_summary_label()}>
      <View style={styles.doodle} pointerEvents="none" accessible={false} importantForAccessibility="no-hide-descendants">
        <Svg width={44} height={44} viewBox="0 0 64 64" fill="none" stroke={theme.tokens.text.secondary} strokeWidth={2.2} strokeLinecap="round" strokeLinejoin="round">
          <Path d="M10 30h44l-3 24H13z" /><Path d="M14 40h36" stroke={ASSISTANT_GLOW} /><Path d="M22 30V14l5 4 5-4v16" /><Path d="M40 30l6-18 5 2-5 16" />
        </Svg>
      </View>
      {greeting ? <Text style={styles.greeting} accessibilityRole="header">{greeting[1]}</Text> : null}
      <RichText text={rest} cards={cards} handlers={handlers} serverId={serverId} />
      {extra}
    </View>
    <BubbleActions text={text} ts={ts} serverId={serverId} />
  </View>;
}

function RichText({ text, cards, handlers, serverId }: { text: string; cards: ReadonlyMap<string, AssistantCard>; handlers: CardHandlers; serverId: string }) {
  const { theme } = useUnistyles();
  const md = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const muted = useMemo(() => mkMutedMarkdownStyle(theme), [theme]);
  const pieces = useMemo(() => splitCardLinks(text), [text]);
  const suggestion = handlers.suggestion;
  // Tarefa citada vira o cartão de sugestão inteiro, e o motivo logo abaixo do link vai para dentro dele.
  const taskAt = (p: MessagePiece | undefined) => (p?.kind === 'card' && cards.get(p.id)?.type === 'task' && suggestion ? cards.get(p.id) : undefined);
  const out: React.ReactNode[] = [];
  for (let i = 0; i < pieces.length; i++) {
    const p = pieces[i];
    const task = taskAt(p);
    if (task?.type === 'task' && suggestion) {
      const why: string[] = [];
      while (pieces[i + 1]?.kind === 'why') why.push((pieces[++i] as { text: string }).text);
      out.push(<SuggestionCard key={i} card={task} serverId={serverId} handlers={suggestion} why={why.length ? why.join('\n') : undefined} />);
      continue;
    }
    out.push(<Piece key={i} piece={p} md={md} muted={muted} indent={indented(pieces, i)} cards={cards} handlers={handlers} serverId={serverId} />);
  }
  return <View style={styles.pieces}>{out}</View>;
}

// O motivo fica alinhado com o título do item de cima.
const indented = (pieces: MessagePiece[], i: number) => {
  for (let k = i - 1; k >= 0; k--) {
    const p = pieces[k];
    if (p.kind === 'card') return p.bullet;
    if (p.kind !== 'why') return false;
  }
  return false;
};

function Piece({ piece, md, muted, indent, cards, handlers, serverId }: {
  piece: MessagePiece; md: Markdown; muted: Markdown; indent: boolean; cards: ReadonlyMap<string, AssistantCard>; handlers: CardHandlers; serverId: string;
}) {
  if (piece.kind === 'markdown') return <EnrichedMarkdownText markdown={piece.text} markdownStyle={md} flavor="github" onLinkPress={({ url }) => openTextLink(url)} />;
  if (piece.kind === 'why') return <View style={indent ? styles.why : null}>
    <EnrichedMarkdownText markdown={piece.text} markdownStyle={muted} flavor="github" onLinkPress={({ url }) => openTextLink(url)} />
  </View>;
  return <CardLink title={piece.title} bullet={piece.bullet} card={cards.get(piece.id)} handlers={handlers} serverId={serverId} />;
}

const STATE_TEXT: Partial<Record<AssistantCard['state'], () => string>> = {
  started: m.assistant_state_started, hidden: m.assistant_state_hidden, approved: m.assistant_state_approved,
  sent: m.assistant_state_sent, uncertain: m.assistant_state_uncertain,
};
const stateText = (card: AssistantCard) => {
  if (isAssistantCardExpired(card)) return m.assistant_state_expired();
  if (isAssistantCardSuperseded(card)) {
    return card.superseded_by === 'direct' ? m.assistant_state_superseded_direct() : m.assistant_state_superseded();
  }
  if (card.state === 'failed') return m.assistant_state_failed({ error: card.error ?? '' });
  // Aprovado e devolvido sem sair: o motivo fica ao lado do Aprovar.
  if (card.state === 'open' && card.type === 'action' && card.error) return m.assistant_state_failed({ error: card.error });
  return STATE_TEXT[card.state]?.();
};
const stateColor = (card: AssistantCard, theme: Theme, muted: string) =>
  card.state === 'failed' || card.state === 'uncertain' || (card.state === 'open' && card.error) ? theme.tokens.status.error
    : card.state === 'sent' || card.state === 'started' ? theme.tokens.status.success : muted;

/** Aprovar do cartão de ação aberto; `approve` troca o Aprovar direto, `approveLabel` o rótulo dele. A tarefa usa a frase de abertura. */
function ActionPill({ card, busy, handlers, approve = handlers.onApprove, approveLabel = m.assistant_approve() }: {
  card: AssistantCard; busy: boolean; handlers: CardHandlers; approve?: (card: AssistantCard) => void; approveLabel?: string;
}) {
  return <Pill label={approveLabel} icon="Send" disabled={busy} onPress={() => approve(card)} />;
}

/** Tarefa que já virou sessão nesta máquina: o cartão leva até ela. */
const opensSession = (card: AssistantCard) => card.type === 'task' && card.state === 'started' && !!card.session;
function OpenSessionPill({ card, handlers }: { card: AssistantCard; handlers: CardHandlers }) {
  return <Pill label={m.assistant_open_session()} icon="SquareTerminal" onPress={() => handlers.onOpenSession(card)} />;
}

/** O cartão citado na mensagem: o título abre o cartão inteiro; a ação fica sempre à vista. */
function CardLink({ title, bullet, card, handlers, serverId }: { title: string; bullet: boolean; card?: AssistantCard; handlers: CardHandlers; serverId: string }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const [open, setOpen] = useState(false);
  const busy = !!card && handlers.busy.has(card.id);
  // A ação aprovada daqui não mostrou o texto: a confirmação mostra o que sai, montado pelo servidor.
  const approve = (k: AssistantCard) => {
    if (k.type !== 'action') return;
    Alert.alert(m.assistant_approve_confirm(), k.preview, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.assistant_approve(), onPress: () => handlers.onApprove(k) },
    ]);
  };
  const status = card ? stateText(card) : undefined;
  return <View style={styles.linkWrap}>
    <View style={styles.linkRow}>
      {bullet ? <View style={[styles.bullet, { backgroundColor: theme.tokens.text.muted }]} /> : null}
      <Pressable onPress={card ? () => setOpen((v) => !v) : undefined} disabled={!card} hitSlop={6} style={styles.linkTitle}
        accessibilityRole={card ? 'button' : 'text'} accessibilityState={card ? { expanded: open } : undefined}>
        <Text style={[styles.linkText, { color: card ? theme.tokens.accent.base : theme.tokens.text.primary }]}>{title}</Text>
      </Pressable>
      {card?.state === 'open' && card.type === 'action' ? <ActionPill card={card} busy={busy} handlers={handlers} approve={approve} approveLabel={m.assistant_link_approve()} />
        : card && opensSession(card) ? <OpenSessionPill card={card} handlers={handlers} />
        : card && status ? <Text style={[styles.linkState, { color: stateColor(card, theme, c.muted) }]}
          accessibilityLiveRegion="polite" numberOfLines={2}>{status}</Text> : null}
    </View>
    {open && card ? <CardView card={card} busy={busy} handlers={handlers} serverId={serverId} /> : null}
  </View>;
}

export function CardView({ card, busy, handlers, serverId }: { card: AssistantCard; busy: boolean; handlers: CardHandlers; serverId: string }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const status = stateText(card);
  if (card.type === 'task' && handlers.suggestion) return <SuggestionCard card={card} serverId={serverId} handlers={handlers.suggestion} />;
  if (isHelpCreate(card)) return <HelpCard card={card} busy={busy} handlers={handlers} status={status} statusColor={stateColor(card, theme, c.muted)} />;
  return <View style={[styles.card, { borderColor: c.border }]}>
    {card.type === 'task' ? <>
      <Text style={styles.tag}>{m.assistant_task_tag()}</Text>
      <Text style={styles.cardTitle}>{card.title}</Text>
      <Text selectable style={styles.cardBody}>{card.context}</Text>
      {card.cwd || card.provider ? <Text selectable style={styles.tag}>{[card.cwd, card.provider].filter(Boolean).join(' · ')}</Text> : null}
      {card.links.map((link) => <Text key={link} selectable style={[styles.tag, { color: c.accentText }]}>{link}</Text>)}
    </> : card.integration === HANGAR && hangarPreviewParts(card.preview) ? <HangarProposal parts={hangarPreviewParts(card.preview)!} /> : <>
      <Text style={styles.tag}>{m.assistant_action_tag({ integration: card.integration, tool: card.tool })}</Text>
      {/* O texto exato que sai, montado pelo servidor: é ele que a pessoa aprova. */}
      <Text selectable style={styles.calls}>{card.preview}</Text>
    </>}
    {card.state === 'open' && card.type === 'action' ? <>
      {status ? <Text selectable style={[styles.tag, { color: stateColor(card, theme, c.muted) }]}>{status}</Text> : null}
      <View style={styles.cardActions}>
        <Pill label={m.assistant_hide()} onPress={() => handlers.onHide(card)} disabled={busy} />
        <ActionPill card={card} busy={busy} handlers={handlers} />
      </View>
    </> : status ? <Text selectable accessibilityLiveRegion="polite"
      style={[styles.tag, { color: stateColor(card, theme, c.muted) }]}>{status}</Text> : null}
    {opensSession(card) ? <View style={styles.cardActions}><OpenSessionPill card={card} handlers={handlers} /></View> : null}
  </View>;
}

/** O `integration` do cartão de ação que o Assistente propõe pelo Hangar. */
const HANGAR = 'Hangar';

/** A ação do Hangar se lê como frase ("Recado para x:\n\ntexto", montada pelo servidor): o título em cima e o texto que vai
 * junto em citação, como no cartão de ação feita. Só a integração mostra os argumentos como código. */
function HangarProposal({ parts: [head, text] }: { parts: [string, string] }) {
  const c = useSettingsColors();
  return <>
    <Text selectable style={styles.cardTitle}>{head}</Text>
    {text ? <View style={[styles.proposalQuote, { borderLeftColor: c.borderStrong }]}><Text selectable style={styles.cardBody}>{text}</Text></View> : null}
  </>;
}

const quietOpen = (n: number | undefined) => (!n ? '' : n === 1 ? m.assistant_quiet_open_one() : m.assistant_quiet_open({ n }));

/** As pendências da mensagem: no resumo, agrupadas por tipo com o cabeçalho; nas outras, só as linhas. Embaixo, o que ficou
 * de fora. */
function PendingBlock({ list, grouped, filtered, cards, handlers }: {
  list: readonly AssistantPending[]; grouped: boolean; filtered: readonly AssistantFiltered[]; cards: ReadonlyMap<string, AssistantCard>;
  handlers: CardHandlers;
}) {
  const { theme } = useUnistyles();
  const row = (p: AssistantPending) => <PendingRow key={p.id} pending={p} cards={cards} handlers={handlers} />;
  return <View style={styles.pendings}>
    {grouped ? groupAssistantPendings(list).map((g) => <View key={g.kind} style={styles.pendingGroup}>
      <View style={styles.section}>
        <Text style={styles.sectionText} accessibilityRole="header">{PENDING_SECTION[g.kind]()}</Text>
        <View style={[styles.sectionCount, { backgroundColor: withAlpha(theme.tokens.text.primary, 0.08) }]}>
          <Text style={styles.sectionCountText}>{g.items.length}</Text>
        </View>
      </View>
      {g.items.map(row)}
    </View>) : list.map(row)}
    {filtered.length ? <FilteredFooter list={filtered} /> : null}
  </View>;
}

/** Uma pendência: o título abre o cartão dela; à direita, a ação da vez ou o estado. */
const PendingRow = memo(function PendingRow({ pending: p, cards, handlers }: {
  pending: AssistantPending; cards: ReadonlyMap<string, AssistantCard>; handlers: CardHandlers;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const muted = useMemo(() => mkMutedMarkdownStyle(theme), [theme]);
  const [open, setOpen] = useState(false);
  const reply = p.reply_card ? cards.get(p.reply_card) : undefined;
  const task = p.task_card ? cards.get(p.task_card) : undefined;
  const pill = assistantPendingPill(p, reply, task);
  const status = pendingStatus(p);
  // Em andamento, resolvida ou dispensada não pede nada: o título é só texto.
  const linked = p.state === 'open' || p.state === 'snoozed';
  // Fecha ao sair: a pendência que reabre não volta com o cartão já aberto.
  if (!linked && open) setOpen(false);
  return <View style={styles.linkWrap}>
    <View style={styles.linkRow}>
      <View style={[styles.bullet, { backgroundColor: theme.tokens.text.muted }]} />
      {linked ? <Pressable onPress={() => setOpen((v) => !v)} hitSlop={6} style={styles.linkTitle} accessibilityRole="button"
        accessibilityState={{ expanded: open }}>
        <Text style={[styles.linkText, { color: theme.tokens.accent.base }]}>{p.title}</Text>
      </Pressable> : <Text style={[styles.linkTitle, styles.plainTitle]}>{p.title}</Text>}
      {pill ? <RowPill pill={pill} pending={p} handlers={handlers} onOpen={() => setOpen(true)} />
        : status ? <Text style={[styles.linkState, { color: status.ok ? theme.tokens.status.success : c.muted }]}
          accessibilityLiveRegion="polite" numberOfLines={2}>{status.text}</Text> : null}
    </View>
    {p.why ? <View style={styles.why}>
      <EnrichedMarkdownText markdown={p.why} markdownStyle={muted} flavor="github" onLinkPress={({ url }) => openTextLink(url)} />
    </View> : null}
    {open && linked ? <PendingCard pending={p} reply={reply} task={task} handlers={handlers} /> : null}
  </View>;
});

function RowPill({ pill, pending, handlers, onOpen }: { pill: AssistantPendingPill; pending: AssistantPending; handlers: CardHandlers; onOpen: () => void }) {
  const actions = handlers.pending;
  const sends = useSuggestionState((s) => pill.kind === 'start' && pill.card.type === 'task' && cardSends(pill.card, s.newSession));
  if (pill.kind === 'view') return <Button kind="primary" label={m.assistant_pending_view()} onPress={onOpen} />;
  if (pill.kind === 'charge') return <Button kind="primary" label={m.assistant_owed_charge()} onPress={onOpen} />;
  if (pill.kind === 'reply') {
    return <Button label={pending.kind === 'promised' ? m.assistant_pending_draft() : m.assistant_pending_reply()} onPress={onOpen} />;
  }
  if (pill.kind === 'start') {
    const card = pill.card;
    const suggestion = handlers.suggestion;
    // Abre o cartão junto: o andamento e um erro aparecem na frase dele.
    return suggestion && card.type === 'task' ? <Button label={sends ? m.assistant_suggest_send() : m.assistant_start()}
      onPress={() => { onOpen(); void launchCard(card, suggestion); }} disabled={handlers.busy.has(card.id)} /> : null;
  }
  const session = pill.session;
  return actions ? <Button label={m.assistant_open_session()} onPress={() => actions.onOpenSession(session)} /> : null;
}

/** De onde a pendência veio e o que foi dito. */
export function PendingOrigin({ pending: p, sourceName }: { pending: AssistantPending; sourceName: (source: string) => string }) {
  const c = usePalette();
  const when = pendingWhen(p.at);
  const source = sourceName(p.source);
  return <>
    <Text style={[styles.tag, { color: c.sub }]}>{p.who ? m.assistant_pending_tag_who({ source, who: p.who, when }) : m.assistant_pending_tag({ source, when })}</Text>
    {p.quote ? <View style={[styles.quote, { borderLeftColor: c.line2 }]}>
      <Text selectable style={[styles.quoteText, { color: c.ink }]}>{p.quote}</Text>
      {/* Só quem espera resposta tem a última mensagem de outra pessoa; a promessa é do próprio dono, e a entrega não pede resposta. */}
      {p.kind === 'waiting' && !p.owed ? <Text style={[styles.quoteNote, { color: c.ter }]}>{m.assistant_pending_last_not_yours()}</Text> : null}
    </View> : null}
  </>;
}

/** O que a pendência traz: de onde veio, a citação, o rascunho de resposta, a tarefa e o dispensar. */
function PendingCard({ pending: p, reply, task, handlers }: {
  pending: AssistantPending; reply?: AssistantCard; task?: AssistantCard; handlers: CardHandlers;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const actions = handlers.pending;
  const [menu, setMenu] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const busy = handlers.busy.has(pendingBusyKey(p.id));
  const act = (action: 'resolve' | 'week' | 'tomorrow' | 'mute') => {
    setMenu(false);
    actions?.onAction(p, action);
  };
  // O envio daqui mostra o que sai, montado pelo servidor, como o Aprovar do cartão citado.
  const send = (card: AssistantCard) => {
    if (card.type !== 'action') return;
    Alert.alert(m.assistant_approve_confirm(), card.preview, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.assistant_pending_send(), onPress: () => handlers.onApprove(card) },
    ]);
  };
  const save = async (card: AssistantCard, text: string) => {
    if (actions && await actions.onEditCard(card, text)) setEditing(null);
  };
  const status = pendingStatus(p);
  const replyBusy = !!reply && handlers.busy.has(reply.id);
  // Sem campo de texto nos argumentos o servidor não edita: o Editar some.
  const draftText = reply ? assistantDraftText(reply) : null;
  const replyTitle = p.owed ? m.assistant_owed_to({ who: p.who ?? p.title, source: actions?.sourceName(p.source) ?? p.source }) : m.assistant_pending_reply_title();
  const menuItems = [
    // Na entrega, o "Já veio" fora do menu é esta mesma ação.
    ...(p.owed ? [] : [{ action: 'resolve' as const, title: m.assistant_pending_done(), hint: m.assistant_pending_done_hint() }]),
    { action: 'week' as const, title: m.assistant_pending_later(), hint: m.assistant_pending_later_hint() },
    { action: 'mute' as const, title: m.assistant_pending_mute(), hint: m.assistant_pending_mute_hint() },
  ];
  return <Animated.View entering={reduced ? undefined : FadeIn.duration(160)} style={[styles.card, { borderColor: c.border }]}>
    <PendingOrigin pending={p} sourceName={actions?.sourceName ?? ((source) => source)} />
    {reply?.type === 'action' ? <View style={[styles.opt, { borderColor: c.border, backgroundColor: theme.tokens.bg.base }]}>
      <Text style={styles.optTitle}>{replyTitle}</Text>
      {editing !== null
        ? <TextInput multiline autoFocus value={editing} onChangeText={setEditing} accessibilityLabel={replyTitle}
          style={[styles.draft, styles.draftInput, { borderColor: c.borderStrong }]} />
        : <Text selectable style={styles.draft}>{reply.preview}</Text>}
      {reply.state !== 'open' || reply.error ? <CardStatus card={reply} handlers={handlers} /> : null}
      {reply.state !== 'open' ? null
        : editing !== null ? <View style={styles.cardActions}>
          <Button kind="ghost" label={m.comum_cancelar()} onPress={() => setEditing(null)} disabled={replyBusy} />
          <Button kind="primary" label={m.assistant_pending_edit_save()} busy={replyBusy} disabled={!editing.trim()}
            onPress={() => void save(reply, editing.trim())} />
        </View> : <View style={styles.cardActions}>
          {actions && draftText !== null ? <Button kind="ghost" label={m.assistant_pending_edit()} onPress={() => setEditing(draftText)} disabled={replyBusy} /> : null}
          <Button kind="primary" label={m.assistant_pending_send()} onPress={() => send(reply)} busy={replyBusy} />
        </View>}
    </View> : null}
    {task?.type === 'task' ? <View style={[styles.opt, { borderColor: c.border, backgroundColor: theme.tokens.bg.base }]}>
      <Text style={styles.optTitle}>{m.assistant_pending_task_title()}</Text>
      <Text selectable style={styles.cardBody}>{task.context}</Text>
      {handlers.suggestion ? <LaunchBlock card={task} handlers={handlers.suggestion} /> : <CardStatus card={task} handlers={handlers} />}
    </View> : null}
    {p.state === 'open' && actions ? <>
      <View style={styles.cardActions}>
        <Button kind="ghost" label={m.assistant_pending_dismiss()} onPress={() => setMenu((v) => !v)} disabled={busy} />
        <Button kind="ghost" label={m.assistant_pending_remind()} onPress={() => act('tomorrow')} busy={busy} />
        {p.owed ? <Button label={m.assistant_owed_arrived()} onPress={() => act('resolve')} disabled={busy} /> : null}
      </View>
      {menu ? <View style={[styles.menu, { borderColor: c.borderStrong, backgroundColor: c.hover }]}>
        {menuItems.map((it) => <Pressable key={it.action} onPress={() => act(it.action)} disabled={busy} accessibilityRole="button"
          accessibilityLabel={it.title} style={styles.menuItem}>
          <Text style={styles.menuTitle}>{it.title}</Text>
          <Text style={styles.menuHint}>{it.hint}</Text>
        </Pressable>)}
      </View> : null}
    </> : status ? <Text accessibilityLiveRegion="polite" style={[styles.tag, { color: status.ok ? theme.tokens.status.success : c.muted }]}>
      {status.text}
    </Text> : null}
  </Animated.View>;
}

/** O estado do cartão já usado, como no cartão solto. */
function CardStatus({ card, handlers }: { card: AssistantCard; handlers: CardHandlers }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const status = stateText(card);
  return <>
    {status ? <Text selectable accessibilityLiveRegion="polite" style={[styles.tag, { color: stateColor(card, theme, c.muted) }]}>{status}</Text> : null}
    {opensSession(card) ? <View style={styles.cardActions}><OpenSessionPill card={card} handlers={handlers} /></View> : null}
  </>;
}

/** "Deixei de fora…": o que a rodada filtrou, com os títulos à mostra no Ver. */
function FilteredFooter({ list }: { list: readonly AssistantFiltered[] }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [open, setOpen] = useState(false);
  return <View style={[styles.foot, { borderTopColor: c.border }]}>
    <View style={styles.footRow}>
      <Text style={styles.footText}>{assistantFilteredText(list)}</Text>
      <Pressable onPress={() => setOpen((v) => !v)} hitSlop={10} accessibilityRole="button" accessibilityState={{ expanded: open }}>
        <Text style={styles.footLink}>{open ? m.assistant_pending_filtered_hide() : m.assistant_pending_filtered_show()}</Text>
      </Pressable>
    </View>
    {open ? list.map((f, i) => <View key={i} style={styles.footItem}>
      <View style={[styles.bullet, { backgroundColor: theme.tokens.text.muted }]} />
      <Text selectable style={styles.footText}>{f.title}</Text>
    </View>) : null}
  </View>;
}

const callsText = (round: AssistantRound) =>
  round.calls.length ? round.calls.map((x) => `${x.tool}(${JSON.stringify(x.arguments ?? {})})`).join('\n') : m.assistant_round_no_calls();

function RoundCalls({ round, pendingsOpen }: { round?: RoundView; pendingsOpen: boolean }) {
  if (round && typeof round === 'object' && !('error' in round) && round.steps?.length) return <RoundSteps round={round} steps={round.steps} pendingsOpen={pendingsOpen} />;
  const text = !round || round === 'loading' ? m.assistant_loading()
    : round === 'gone' ? m.assistant_round_gone()
    : 'error' in round ? round.error
    : callsText(round);
  return <Text selectable style={styles.calls}>{text}</Text>;
}

// O WhatsApp não tem logo no app; ele e o próprio Hangar vão de ícone.
const STEP_LOOK: Record<AssistantRoundStepApp, { logo: AssistantIntegrationLogo } | { icon: IconName; color: (theme: Theme) => string }> = {
  slack: { logo: 'slack' }, gmail: { logo: 'gmail' }, calendar: { logo: 'googlecalendar' },
  whatsapp: { icon: 'MessageCircle', color: (t) => t.tokens.status.success },
  hangar: { icon: 'SquareTerminal', color: (t) => t.tokens.accent.base },
  other: { icon: 'Wrench', color: (t) => t.tokens.text.secondary },
};
// Cascata curta ao abrir.
const STEP_ENTER = { distance: 4, duration: 280, slide: 280, curve: [0.23, 1, 0.32, 1] as readonly [number, number, number, number] };

/** "O que ele conferiu": os passos da rodada em palavras do dia a dia; as chamadas cruas ficam nos detalhes técnicos.
 * Com pendência aberta não diz "Nada pedindo você": a linha da rodada já conta quantas esperam. */
function RoundSteps({ round, steps, pendingsOpen }: { round: AssistantRound; steps: readonly AssistantRoundStep[]; pendingsOpen: boolean }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const ok = theme.tokens.status.success;
  return <Animated.View entering={enterUp(0, { ...STEP_ENTER, reduced })} style={styles.stepsBox}>
    <Text style={styles.stepsHead} accessibilityRole="header">{m.assistant_round_checked()}</Text>
    {steps.map((s, i) => <Animated.View key={i} entering={enterUp(Math.min(i + 1, 5) * 30, { ...STEP_ENTER, reduced })} style={styles.step}>
      <StepIcon app={s.app} />
      <View style={styles.stepTexts}>
        <Text style={styles.stepTitle}>{s.title}</Text>
        {s.detail ? <Text style={styles.stepDetail}>{s.detail}</Text> : null}
      </View>
    </Animated.View>)}
    {pendingsOpen ? null : <View style={[styles.stepResult, { backgroundColor: withAlpha(ok, 0.08) }]}>
      <Icon name="Check" size={16} color={ok} />
      <Text style={[styles.stepResultText, { color: ok }]}>{m.assistant_round_quiet_result()}</Text>
    </View>}
    <View style={styles.tech}>
      <Disclosure title={m.assistant_round_technical()}><Text selectable style={styles.calls}>{callsText(round)}</Text></Disclosure>
    </View>
  </Animated.View>;
}

function StepIcon({ app }: { app: AssistantRoundStepApp }) {
  const { theme } = useUnistyles();
  // App que o servidor ainda não conhece cai no ícone genérico.
  const look = STEP_LOOK[app] ?? STEP_LOOK.other;
  if ('logo' in look) return <AppLogo logo={look.logo} size={30} />;
  return <View style={styles.stepTile}><Icon name={look.icon} size={17} color={look.color(theme)} /></View>;
}

/** "● ● ● lendo Slack…" enquanto a rodada corre: o que ela lê agora, ou o genérico antes da primeira leitura. */
export function ReadingRow({ what }: { what: string | null }) {
  const reduced = useReducedMotion();
  return <View style={styles.reading} accessibilityLiveRegion="polite">
    <View style={styles.dots}>{[0, 1, 2].map((k) => <Dot key={k} index={k} still={reduced} />)}</View>
    <Text style={styles.readingText}>{what ? m.assistant_reading({ names: what }) : m.assistant_reading_generic()}</Text>
  </View>;
}

function Dot({ index, still }: { index: number; still: boolean }) {
  const t = useSharedValue(0);
  useEffect(() => {
    if (still) return;
    t.value = withDelay(index * 150, withRepeat(withSequence(withTiming(1, { duration: 300 }), withTiming(0, { duration: 300 }), withTiming(0, { duration: 400 })), -1, false));
    return () => cancelAnimation(t);
  }, [still, index, t]);
  const style = useAnimatedStyle(() => ({ opacity: 0.35 + 0.65 * t.value, transform: [{ translateY: -4 * t.value }] }));
  return <Animated.View style={[styles.dot, style]} />;
}

const styles = StyleSheet.create((theme) => ({
  item: { alignSelf: 'stretch', alignItems: 'flex-start', gap: theme.base.space[1] },
  // A coluna da bolha do dono, à direita, com as miniaturas e os arquivos embaixo do texto.
  owner: { alignSelf: 'stretch', alignItems: 'flex-end', gap: theme.base.space[2] },
  ownerThumbs: { maxWidth: '82%', justifyContent: 'flex-end' },
  // O cartão de arquivo estica até a largura do pai: com largura fixa ele não vaza pela esquerda.
  ownerFiles: { width: '82%', gap: theme.base.space[2] },
  expiredRow: { maxWidth: '82%', flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: theme.base.space[1] },
  expired: { borderWidth: 1, borderStyle: 'dashed', borderColor: theme.tokens.border.default, borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  expiredText: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  rich: { alignSelf: 'stretch', gap: theme.base.space[1] },
  pieces: { gap: theme.base.space[1.5] },
  system: { alignSelf: 'stretch', borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[2] },
  time: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted, paddingHorizontal: theme.base.space[1] },
  summary: { alignSelf: 'stretch', gap: theme.base.space[2], padding: theme.base.space[3], borderRadius: theme.base.radius.lg, borderWidth: 1,
    borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme) },
  doodle: { position: 'absolute', top: theme.base.space[2], right: theme.base.space[2], opacity: 0.9 },
  greeting: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary, paddingRight: theme.base.space[10] },
  why: { paddingLeft: theme.base.space[4] },
  linkWrap: { gap: theme.base.space[2] },
  ownerBubbleWrap: { alignSelf: 'flex-end', maxWidth: '88%', alignItems: 'flex-end', gap: theme.base.space[1] },
  ownerMentionBubble: { borderRadius: theme.base.radius.lg, borderBottomRightRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  linkRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 36 },
  bullet: { width: 5, height: 5, borderRadius: theme.base.radius.full, marginHorizontal: theme.base.space[1] },
  linkTitle: { flex: 1, minWidth: 0 },
  linkText: { fontSize: theme.base.text.base * theme.conversa.texto, fontWeight: theme.base.weight.semibold, textDecorationLine: 'underline' },
  linkState: { fontSize: theme.base.text.xs, maxWidth: '40%', textAlign: 'right' },
  quietWrap: { alignItems: 'center', gap: theme.base.space[1] },
  quiet: { minHeight: 32, justifyContent: 'center', borderWidth: 1, borderStyle: 'dashed', borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[3] },
  quietText: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  calls: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, color: theme.tokens.text.primary,
    backgroundColor: withAlpha(theme.tokens.text.primary, 0.06), borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  stepsBox: { alignSelf: 'stretch', borderWidth: 1, borderColor: theme.tokens.border.subtle, borderRadius: theme.base.radius.lg,
    backgroundColor: superficie(theme), padding: theme.base.space[1.5], gap: theme.base.space[0.5] },
  stepsHead: { fontSize: theme.base.text.xxs, letterSpacing: 0.6, textTransform: 'uppercase', color: theme.tokens.text.muted,
    paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[1] },
  step: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  stepTile: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderWidth: 1, borderColor: theme.tokens.border.subtle,
    backgroundColor: theme.tokens.bg.base, alignItems: 'center', justifyContent: 'center' },
  stepTexts: { flex: 1, minWidth: 0 },
  stepTitle: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  stepDetail: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  stepResult: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], marginTop: theme.base.space[1] },
  stepResultText: { flexShrink: 1, fontSize: theme.base.text.sm },
  tech: { paddingHorizontal: theme.base.space[3] },
  card: { alignSelf: 'stretch', borderWidth: 1, borderRadius: theme.base.radius.lg, padding: theme.base.space[3], gap: theme.base.space[1.5], backgroundColor: superficie(theme) },
  tag: { fontSize: theme.base.text.xxs, color: theme.tokens.text.secondary },
  cardTitle: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  cardBody: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  proposalQuote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2] },
  cardActions: { flexDirection: 'row', flexWrap: 'wrap', justifyContent: 'flex-end', gap: theme.base.space[2], marginTop: theme.base.space[1] },
  reading: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[1] },
  dots: { flexDirection: 'row', gap: theme.base.space[1], alignItems: 'center', height: 16 },
  dot: { width: 7, height: 7, borderRadius: theme.base.radius.full, backgroundColor: ASSISTANT_GLOW },
  readingText: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  pendings: { gap: theme.base.space[1] },
  pendingGroup: { gap: theme.base.space[1] },
  section: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], marginTop: theme.base.space[2] },
  sectionText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold, letterSpacing: 0.6, textTransform: 'uppercase',
    color: theme.tokens.text.muted },
  sectionCount: { borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2] },
  sectionCountText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.secondary },
  plainTitle: { fontSize: theme.base.text.base * theme.conversa.texto, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  quote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2], paddingVertical: theme.base.space[0.5], gap: theme.base.space[0.5] },
  quoteText: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  quoteNote: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  opt: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[2], gap: theme.base.space[1.5] },
  optTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  draft: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary, backgroundColor: withAlpha(theme.tokens.text.primary, 0.06),
    borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  draftInput: { borderWidth: 1, minHeight: 88, textAlignVertical: 'top' },
  menu: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[1] },
  menuItem: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5] },
  menuTitle: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  menuHint: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  foot: { borderTopWidth: 1, marginTop: theme.base.space[2], paddingTop: theme.base.space[2], gap: theme.base.space[1] },
  footRow: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[1.5] },
  footText: { flexShrink: 1, fontSize: theme.base.text.xs, color: theme.tokens.text.muted },
  footLink: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.secondary, textDecorationLine: 'underline' },
  footItem: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1] },
}));
