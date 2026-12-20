import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ActivityIndicator, Pressable, Text, View, type LayoutChangeEvent } from 'react-native';
import Animated, {
  cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming, type EntryExitAnimationFunction,
} from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  editedFields, folderLabel, isAssistantCardSuperseded, launchFromCard, machineLabel, providerName, rotuloEstado, type AssistantCard, type AssistantIntegrationLogo,
  type AssistantLaunch, type AssistantOpened, type AssistantLaunchToken, type AssistantPending, type AssistantTaskSuggestion,
} from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { HangarMark } from '../../ui/HangarMark';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { haptic } from '../../ui/haptics';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { superficie } from '../../theme/superficie';
import { useSettingsColors, withAlpha } from '../config/colors';
import { effortLabel } from '../pills/pills';
import { openSession, useLiveSessionState } from '../worktrees/worktreeUi';
import { AppLogo } from './AssistantApps';
import { AssistantMark } from './AssistantMark';
import { useIsFocused } from 'expo-router';
import { Collapse, EASE_OUT, Tap } from './AssistantPageParts';
import { useAssistantSnapshot } from './model';
import { pendingWhen } from './page';
import { serverForMachine, sessionTarget, splitSessionRef, type CreatedSession, type LaunchOutcome } from './suggestion';
import { accountsKey, loadAccounts, loadModels, modelsKey, useLoaded } from './suggestionData';
import {
  cardSends, currentLaunch, openSuggestionSheet, resetLaunch, setCreated, setLaunchPhase, useSuggestionState, type SuggestionSheetPart,
} from './suggestionState';
import * as m from '@hangar/core/src/paraglide/messages';

/** O que a conversa do Assistente dá ao cartão de sugestão. */
export interface SuggestionHandlers {
  ownerServerId: string;
  /** Cria a sessão e marca o cartão; não troca o cartão na conversa: quem troca é `commit`, depois do ✓. */
  /** `created`: a sessão que um Iniciar anterior já abriu; só falta marcar o cartão. */
  onLaunch: (card: AssistantTaskSuggestion, choice: AssistantLaunch, created: CreatedSession | null) => Promise<LaunchOutcome>;
  /** `session`: o destino que a frase mostra (o trocado aqui ou o sugerido). */
  onSend: (card: AssistantTaskSuggestion, session: string) => Promise<LaunchOutcome>;
  commit: (card: AssistantCard) => void;
  sourceLogo: (source: string) => AssistantIntegrationLogo | null;
  sourceName: (source: string) => string;
}

/** Máquina do app → identificador. Fora dos handlers: a resposta de cada máquina redesenha só o cartão e as folhas, não a
 * lista inteira. */
export const SuggestionIdentities = createContext<ReadonlyMap<string, string>>(new Map());
/** Máquinas do app cujo identificador ainda está sendo lido; fora dele e sem identificador, a leitura falhou. */
export const SuggestionIdentitiesLoading = createContext<ReadonlySet<string>>(new Set());

/** A máquina do app onde a escolha abre (`null` = desconhecida) e o servidor dela. */
export function useChoiceServer(machine: string | null | undefined, ownerServerId: string) {
  const identities = useContext(SuggestionIdentities);
  const serverId = serverForMachine(machine, ownerServerId, identities);
  const server = useServers((s) => (serverId ? s.servers.find((x) => x.id === serverId) : undefined));
  return { serverId, server, identities };
}

// O ✓ fica à vista antes de o cartão virar "Aberta no…".
const DONE_MS = 520;

// Troca de valor: o novo entra subindo 3 pt e aparecendo (o desfoque do desktop não existe no celular).
const swapIn: EntryExitAnimationFunction = () => {
  'worklet';
  return {
    initialValues: { opacity: 0, transform: [{ translateY: 3 }] },
    animations: { opacity: withTiming(1, { duration: 200, easing: EASE_OUT }), transform: [{ translateY: withTiming(0, { duration: 240, easing: EASE_OUT }) }] },
  };
};
// Ponto de "trocado": nasce de 40% e cresce.
const popIn: EntryExitAnimationFunction = () => {
  'worklet';
  return {
    initialValues: { opacity: 0, transform: [{ scale: 0.4 }] },
    animations: { opacity: withTiming(1, { duration: 200 }), transform: [{ scale: withTiming(1, { duration: 280, easing: EASE_OUT }) }] },
  };
};
const fadeIn: EntryExitAnimationFunction = () => {
  'worklet';
  return { initialValues: { opacity: 0, transform: [{ scale: 0.9 }] },
    animations: { opacity: withTiming(1, { duration: 180 }), transform: [{ scale: withTiming(1, { duration: 220, easing: EASE_OUT }) }] } };
};

/** O que abriu de fato, com a sugestão onde a resposta não disse. Só o campo ausente (servidor antigo) volta à sugerida: o
 * `null` é o que abriu (`machine` a dona, `model` e `effort` o padrão). */
function openedLaunch(card: AssistantTaskSuggestion, o: AssistantOpened | null | undefined = card.opened): AssistantLaunch {
  const base = launchFromCard(card);
  if (!o) return base;
  return { machine: said(o.machine, base.machine), cwd: said(o.cwd, base.cwd), provider: said(o.provider, base.provider),
    model: said(o.model, base.model), effort: said(o.effort, base.effort), account: said(o.account, base.account) };
}
const said = (value: string | null | undefined, fallback: string | null) => (value !== undefined ? value : fallback);
const openedMachine = (o: AssistantOpened, fallback: string | null) => said(o.machine, fallback);

// `task_card` → pendência, montado uma vez por conjunto de pendências do servidor (que troca inteiro a cada mudança).
const byTaskCard = new WeakMap<Readonly<Record<string, AssistantPending>>, Map<string, AssistantPending>>();
function pendingsByTaskCard(all: Readonly<Record<string, AssistantPending>>): Map<string, AssistantPending> {
  let index = byTaskCard.get(all);
  if (!index) {
    index = new Map();
    for (const p of Object.values(all)) if (p.task_card && !index.has(p.task_card)) index.set(p.task_card, p);
    byTaskCard.set(all, index);
  }
  return index;
}

/** A pendência ligada ao cartão (`task_card`), para o cabeçalho de onde veio. */
export const usePendingOf = (serverId: string, cardId: string): AssistantPending | undefined =>
  useAssistantSnapshot((s) => {
    const all = s.pendings[serverId];
    return all ? pendingsByTaskCard(all).get(cardId) : undefined;
  });

/** Ponto verde que pulsa enquanto a sessão trabalha; parado com movimento reduzido. */
function LiveDot({ pulse }: { pulse: boolean }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const t = useSharedValue(0);
  useEffect(() => {
    if (!pulse || reduced) return;
    t.value = withRepeat(withTiming(1, { duration: 1600, easing: Easing.out(Easing.quad) }), -1, false);
    return () => cancelAnimation(t);
  }, [pulse, reduced, t]);
  const ring = useAnimatedStyle(() => ({ opacity: 0.5 * (1 - t.value), transform: [{ scale: 1 + 1.6 * t.value }] }));
  const color = theme.tokens.status.success;
  return <View style={styles.liveBox}>
    {pulse ? <Animated.View style={[styles.liveDot, styles.liveRing, { backgroundColor: color }, ring]} /> : null}
    <View style={[styles.liveDot, { backgroundColor: color }]} />
  </View>;
}

/** O texto que troca de valor com a entrada curta; o primeiro desenho não anima. */
function SwapText({ text, style, sub, subStyle }: { text: string; style: object; sub?: string; subStyle?: object }) {
  const reduced = useReducedMotion();
  const first = useRef(`${text}${sub ?? ''}`);
  const key = `${text}${sub ?? ''}`;
  const animate = !reduced && key !== first.current;
  return <Animated.Text key={key} entering={animate ? swapIn : undefined} style={style} numberOfLines={1}>
    {text}{sub ? <Text style={subStyle}>{sub}</Text> : null}
  </Animated.Text>;
}

function Token({ icon, value, sub, edited, onPress, readOnly, label, live }: {
  icon: ReactNode; value: string; sub?: string; edited: boolean; onPress: () => void; readOnly: boolean; label: string; live?: boolean;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  // Aberto, um seletor com caixa e seta; depois de iniciado, só o texto do que abriu.
  const look = readOnly ? styles.tokenPlain : { backgroundColor: withAlpha(theme.tokens.text.primary, 0.055), borderColor: c.borderStrong };
  const body = <View style={[styles.token, look]}>
    <View style={styles.tokenIcon}>{icon}</View>
    <SwapText text={value} sub={sub} style={styles.tokenText} subStyle={styles.tokenSub} />
    {live ? <LiveDot pulse /> : null}
    {readOnly ? null : <Icon name="ChevronDown" size={14} color={c.muted} />}
    {edited ? <Animated.View entering={reduced ? undefined : popIn} style={[styles.edited, { backgroundColor: c.accent, borderColor: theme.tokens.bg.base }]} /> : null}
  </View>;
  if (readOnly) return <View accessible accessibilityLabel={label}>{body}</View>;
  return <Tap onPress={() => { haptic.selection(); onPress(); }} label={label} hitSlop={4} scale={0.98}>{body}</Tap>;
}

/** Um campo da escolha: o nome pequeno em cima e o seletor embaixo, em grade de duas colunas. */
const Field = ({ label, children, wide }: { label: string; children: ReactNode; wide?: boolean }) => <View style={[styles.field, wide && styles.fieldWide]}>
  <Text style={styles.fieldLabel} numberOfLines={1}>{label}</Text>
  {children}
</View>;

/** A escolha em lista (máquina, pasta, agente, conta; ou a sessão de "Mandar para") com os botões; serve ao cartão solto e ao da pendência. */
/** `dismissable`: o cartão solto tem o Dispensar dele; dentro da pendência quem dispensa é a pendência. */
export function LaunchBlock({ card, handlers, dismissable = false }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers; dismissable?: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const edit = useSuggestionState((s) => s.edits[card.id]);
  const target = useSuggestionState((s) => s.targets[card.id]);
  const sends = useSuggestionState((s) => cardSends(card, s.newSession));
  const phase = useSuggestionState((s) => s.launch[card.id]);
  // A sessão já nasceu e só falta marcar o cartão: a frase mostra o que abriu e não se troca mais.
  const created = useSuggestionState((s) => s.created[card.id]);
  const reduced = useReducedMotion();
  const focused = useIsFocused();
  const initial = useMemo(() => launchFromCard(card), [card]);
  const isOpen = card.state === 'open';
  const started = card.state === 'started';
  const sent = card.state === 'sent';
  const view = started ? openedLaunch(card) : created ? openedLaunch(card, created.opened) : edit ?? initial;
  // A frase do que já abriu não é escolha desta tela: nada aparece como editado.
  const edited = isOpen && !created ? editedFields(initial, view) : [];
  const busy = phase?.phase === 'busy' || phase?.phase === 'done';
  const readOnly = !isOpen || busy || !!created;
  const { serverId, server, identities } = useChoiceServer(view.machine, handlers.ownerServerId);
  const own = !!serverId && serverId === handlers.ownerServerId;
  const tags = useSessions((s) => (serverId ? s.tags?.[serverId] ?? null : null));
  // O nome da máquina como a lista mostra; desconhecida, o identificador.
  const machineName = server ? machineLabel(server, tags) : view.machine ?? '—';
  const provider = view.provider ?? 'claude';
  // Só lê a lista quando há um valor para dar nome: o cartão no padrão não pergunta nada à máquina.
  const models = useLoaded(view.model ? modelsKey(server, provider, view.account) : null, () => loadModels(server!, provider, view.account));
  const accounts = useLoaded(view.account ? accountsKey(server, view.provider) : null, () => loadAccounts(server!, view.provider));
  const open = (part: SuggestionSheetPart) => openSuggestionSheet(card, part);
  const is = (k: AssistantLaunchToken) => edited.includes(k);

  const go = () => void launchCard(card, handlers, reduced);

  const modelName = view.model ? models.status === 'ok' ? models.data.find((x) => x.id === view.model || x.alias === view.model)?.name ?? view.model : view.model
    : m.assistant_suggest_model_default();
  const accountName = view.account ? accounts.status === 'ok' ? accounts.data.find((a) => a.id === view.account)?.label ?? folderLabel(view.account) : folderLabel(view.account) : null;
  // A conta automática que abriu aparece com o nome real e a marca de que foi automática.
  const accountValue = accountName ?? m.assistant_suggest_auto_title();
  const accountSub = !accountName ? ` · ${m.assistant_suggest_auto_sub()}`
    : started && card.opened?.account_auto ? ` · ${m.assistant_suggest_auto()}` : undefined;
  // A troca desta tela vale só enquanto o cartão está aberto; depois, quem recebeu é o que o servidor diz.
  const sendTo = (isOpen ? target ?? card.send_to : card.session ?? target ?? card.send_to) ?? '';
  const retargeted = isOpen && !!target && target !== card.send_to;

  const automatic = !view.account || (started && !!card.opened?.account_auto);
  const rows = sends ? <Field wide label={sent ? m.assistant_suggest_sent_to() : m.assistant_suggest_send_to()}>
    <Token icon={<Icon name="SquareTerminal" size={14} color={c.muted} />} value={sendTo.split('::').at(-1) ?? sendTo}
      sub={sendTo.includes('::') ? ` · ${sendTo.split('::')[0]}` : undefined} edited={retargeted}
      readOnly={readOnly} onPress={() => open('target')} label={m.assistant_suggest_token_target({ value: sendTo })} />
  </Field> : <>
    <Field label={m.assistant_suggest_row_machine()}>
      <Token icon={<Icon name="Monitor" size={14} color={c.muted} />} value={machineName} sub={own ? ` · ${m.assistant_suggest_assistant_machine()}` : undefined}
        edited={is('machine')} readOnly={readOnly}
        onPress={() => open('machine')} label={m.assistant_suggest_token_machine({ value: machineName })} />
    </Field>
    <Field label={m.assistant_suggest_row_folder()}>
      <Token icon={<Icon name="Folder" size={14} color={c.muted} />} value={view.cwd ? folderLabel(view.cwd) : m.assistant_suggest_no_folder()}
        sub={view.cwd ? ` · ${homeShort(view.cwd)}` : undefined} edited={is('cwd')} readOnly={readOnly} onPress={() => open('cwd')} label={m.assistant_suggest_token_folder({ value: view.cwd ?? m.assistant_suggest_no_folder() })} />
    </Field>
    <Field label={m.assistant_suggest_row_agent()}>
      <Token icon={<ProviderGlyph provider={provider} size={14} inline />} value={providerName(provider as never)}
        sub={` · ${modelName}${view.effort ? ` · ${effortLabel(view.effort).toLowerCase()}` : ''}`} edited={is('agent')} readOnly={readOnly}
        onPress={() => open('agent')} label={m.assistant_suggest_token_agent({ value: [providerName(provider as never), modelName, view.effort ? effortLabel(view.effort) : ''].filter(Boolean).join(', ') })} />
    </Field>
    <Field label={m.assistant_suggest_row_account()}>
      {/* A conta automática é a que o Assistente escolhe: a marca dele, girando enquanto a escolha está aberta. */}
      <Token icon={automatic ? <AssistantMark size={15} color={c.text} running={isOpen && !busy} active={focused} breathe={false} halo={false} />
        : <Icon name="User" size={14} color={c.muted} />} value={accountValue} sub={accountSub} edited={is('account')} readOnly={readOnly}
        onPress={() => open('account')} label={m.assistant_suggest_token_account({ value: accountValue })} />
    </Field>
  </>;

  const bornOn = serverId ?? handlers.ownerServerId;
  const sessionName = splitSessionRef((started ? card.session : sendTo) ?? '').name;
  // Sem o nome da sessão, a frase sem ele, como no desktop.
  const status = started ? sessionName ? m.assistant_suggest_status_started({ session: sessionName }) : m.assistant_suggest_status_started_plain()
    : sent ? sessionName ? m.assistant_suggest_status_sent({ session: sessionName }) : m.assistant_suggest_status_sent_plain()
    : isOpen ? sends ? m.assistant_suggest_status_send() : m.assistant_suggest_status_open() : '';
  const action = started && card.session ? <OpenButton label={m.assistant_open_session()}
      onPress={() => openRef(card.session!, bornOn, handlers.ownerServerId, identities)} />
    : sent ? <OpenButton label={m.assistant_suggest_view_session()} onPress={() => openRef(sendTo, handlers.ownerServerId, handlers.ownerServerId, identities)} />
    : isOpen ? <>
      {/* Trocar o destino por sessão nova também é mudança: o "voltar à sugestão" volta ao Mandar. */}
      {!created && (edited.length || retargeted || (!sends && !!card.send_to)) ? <Pressable onPress={() => { haptic.selection(); resetLaunch(card.id); }} hitSlop={10}
        accessibilityRole="button" style={styles.reset} disabled={busy}>
        <Animated.Text entering={reduced ? undefined : fadeIn} style={[styles.resetText, { color: c.accentText }]}>{m.assistant_suggest_reset()}</Animated.Text>
      </Pressable> : null}
      <View style={styles.buttons}>
        {dismissable ? <DismissButton card={card} disabled={busy} /> : null}
        <LaunchButton label={sends ? m.assistant_suggest_send() : m.assistant_start()} icon={sends ? 'Send' : 'Zap'}
          phase={phase?.phase === 'busy' || phase?.phase === 'done' ? phase.phase : 'idle'} onPress={go} />
      </View>
    </> : null;

  const tint = started || sent;
  // O Mandar recusado volta a "open" com o erro no cartão (antigo: "failed"); o que pode ter chegado fica "uncertain", sem
  // Mandar de novo. O erro do Iniciar desta tela vem antes.
  const cardError = card.state === 'uncertain' ? card.error ?? m.assistant_state_uncertain()
    : (isOpen || card.state === 'failed') && card.error ? m.assistant_state_failed({ error: card.error }) : null;
  const failure = phase?.phase === 'error' && phase.error ? phase.error : cardError;
  const ok = theme.tokens.status.success;
  const failureText = failure ? <Text selectable accessibilityRole="alert" style={[styles.error, { color: theme.tokens.status.error }]}>{failure}</Text> : null;
  const barView = status || action ? <View style={[styles.bar, dismissable && styles.barFlush, { borderTopColor: tint ? withAlpha(ok, 0.2) : c.border,
    backgroundColor: tint ? withAlpha(ok, 0.06) : withAlpha(theme.tokens.text.primary, 0.025) }]}>
    {status ? <Text style={styles.status} numberOfLines={2}>{status}</Text> : null}
    {action ? <View style={styles.actions}>{action}</View> : null}
  </View> : null;
  // O cartão solto não tem painel: os campos ficam na superfície dele e a barra é a faixa de baixo.
  if (dismissable) return <View style={styles.launchWrap}>
    <View style={[styles.rows, styles.rowsFlush]}>{rows}</View>
    {failureText}
    {barView}
  </View>;
  return <View style={styles.launchWrap}>
    <View style={[styles.launch, { backgroundColor: tint ? withAlpha(ok, 0.045) : withAlpha(theme.tokens.text.primary, 0.035),
      borderColor: tint ? withAlpha(ok, 0.2) : c.border }]}>
      <View style={styles.rows}>{rows}</View>
      {/* A barra de ações: o estado em cima, as ações embaixo; aberta, ela passa a verde. */}
      {barView}
    </View>
    {failureText}
  </View>;
}

/** Iniciar ou Mandar com o que a frase mostra; o ✓ fica à vista um instante antes de o cartão mudar. Falha fica na frase. */
export async function launchCard(card: AssistantTaskSuggestion, handlers: SuggestionHandlers, reduced = false): Promise<void> {
  const state = useSuggestionState.getState();
  const now = state.launch[card.id]?.phase;
  if (card.state !== 'open' || now === 'busy' || now === 'done') return;
  const created = state.created[card.id] ?? null;
  const sends = cardSends(card, state.newSession);
  // Sem pasta a sessão nasceria na home: o menu da pasta abre para escolher.
  if (!sends && !created && !currentLaunch(card, state.edits).cwd) { openSuggestionSheet(card, 'cwd', 'pick-folder'); return; }
  setLaunchPhase(card.id, { phase: 'busy' });
  const out = sends && card.send_to ? await handlers.onSend(card, state.targets[card.id] ?? card.send_to)
    : await handlers.onLaunch(card, currentLaunch(card), created);
  if (!out.ok) {
    haptic.error();
    if (out.created) setCreated(card.id, out.created);
    setLaunchPhase(card.id, { phase: 'error', error: out.error });
    return;
  }
  haptic.success();
  setCreated(card.id, null);
  setLaunchPhase(card.id, { phase: 'done' });
  setTimeout(() => { handlers.commit(out.card); setLaunchPhase(card.id, null); }, reduced ? 0 : DONE_MS);
}

/** "servidor::nome" abre na máquina com aquele identificador; "nome", em `fallbackServerId`. */
function openRef(ref: string, fallbackServerId: string, ownerServerId: string, identities: ReadonlyMap<string, string>) {
  const to = sessionTarget(ref, fallbackServerId, ownerServerId, identities);
  if (to) openSession(to.serverId, to.name);
}

/** Iniciar/Mandar: o rótulo sai, o giro entra, depois o ✓. A largura fica a do rótulo. */
function LaunchButton({ label, icon, phase, onPress }: { label: string; icon: IconName; phase: 'idle' | 'busy' | 'done'; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const [width, setWidth] = useState<number | undefined>();
  const ink = theme.ink.onAccent;
  const enter = reduced ? undefined : fadeIn;
  // O Tap põe o estilo dentro do Pressable: quem cresce na barra é esta caixa.
  return <View style={styles.grow}><Tap onPress={onPress} disabled={phase !== 'idle'} label={label} scale={0.97} hitSlop={6}
    style={[styles.primary, { backgroundColor: theme.tokens.accent.base, minWidth: width === undefined ? undefined : width + theme.base.space[3] * 2 }]}>
    {phase === 'idle' ? <Animated.View key="idle" style={styles.primaryRow}
      onLayout={(e: LayoutChangeEvent) => setWidth((w) => w ?? e.nativeEvent.layout.width)}>
      <Icon name={icon} size={14} color={ink} />
      <Text style={[styles.primaryText, { color: ink }]}>{label}</Text>
    </Animated.View>
      : phase === 'busy' ? <Animated.View key="busy" entering={enter} style={styles.primaryRow}><ActivityIndicator size="small" color={ink} /></Animated.View>
      : <Animated.View key="done" entering={enter} style={styles.primaryRow} accessibilityLiveRegion="polite"><Icon name="Check" size={16} color={ink} /></Animated.View>}
  </Tap></View>;
}

/** O principal do cartão aberto ou entregue: abre a sessão, cheio no verde. */
function OpenButton({ label, onPress }: { label: string; onPress: () => void }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  return <Animated.View entering={reduced ? undefined : fadeIn} style={styles.grow}>
    <Tap onPress={onPress} label={label} scale={0.97} hitSlop={6} style={[styles.primary, { backgroundColor: theme.tokens.status.success }]}>
      <View style={styles.primaryRow}>
        <Icon name="ExternalLink" size={14} color={theme.ink.onAccent} />
        <Text style={[styles.primaryText, { color: theme.ink.onAccent }]}>{label}</Text>
      </View>
    </Tap>
  </Animated.View>;
}

/** O "Dispensar" da barra: sem caixa, abre as opções de descarte. */
function DismissButton({ card, disabled }: { card: AssistantTaskSuggestion; disabled: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  // Descartar no meio do Iniciar (ou logo depois do ✓) esconderia um cartão que está virando sessão.
  return <Pressable onPress={() => { haptic.selection(); openSuggestionSheet(card, 'dismiss'); }} hitSlop={6} disabled={disabled}
    accessibilityRole="button" accessibilityLabel={m.assistant_suggest_dismiss_action()} accessibilityHint={m.assistant_suggest_dismiss()} accessibilityState={{ disabled }}
    style={({ pressed }) => [styles.dismiss, { borderColor: c.border }, pressed && { backgroundColor: withAlpha(theme.tokens.text.primary, 0.08) },
      disabled && styles.closeOff]}>
    <Text style={[styles.dismissText, { color: c.text }]}>{m.assistant_suggest_dismiss_action()}</Text>
  </Pressable>;
}

/** O selo ao lado do título: a sessão que abriu e o estado dela, ou "entregue". */
function StateBadge({ card, handlers }: { card: AssistantTaskSuggestion; handlers: SuggestionHandlers }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const ref = splitSessionRef(card.session ?? '');
  const machine = card.opened ? openedMachine(card.opened, card.machine ?? null) : card.machine ?? null;
  const { serverId } = useChoiceServer(ref.machine ?? machine, handlers.ownerServerId);
  const state = useLiveSessionState(serverId ?? handlers.ownerServerId, ref.name);
  const ok = theme.tokens.status.success;
  if (card.state === 'sent') return <Animated.View entering={reduced ? undefined : popIn} style={[styles.badge, { backgroundColor: withAlpha(ok, 0.12) }]}>
    <Icon name="Check" size={12} color={ok} />
    <Text style={[styles.badgeText, { color: ok }]}>{m.assistant_suggest_delivered()}</Text>
  </Animated.View>;
  if (isAssistantCardSuperseded(card)) return <View style={[styles.badge, { backgroundColor: theme.tokens.bg.elevated }]}>
    <Text style={[styles.badgeText, { color: theme.tokens.text.secondary }]}>
      {card.superseded_by === 'direct' ? m.assistant_state_superseded_direct() : m.assistant_state_superseded()}
    </Text>
  </View>;
  if (card.state !== 'started' || !card.session) return null;
  const text = state ? `${ref.name} · ${rotuloEstado(state).toLowerCase()}` : ref.name;
  return <Animated.View entering={reduced ? undefined : popIn} style={[styles.badge, { backgroundColor: withAlpha(ok, 0.12) }]} accessibilityLiveRegion="polite">
    <LiveDot pulse={state === 'working'} />
    <Text style={[styles.badgeText, { color: ok }]} numberOfLines={1}>{text}</Text>
  </Animated.View>;
}

function SourceTile({ pending, handlers, running }: { pending?: AssistantPending; handlers: SuggestionHandlers; running: boolean }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const focused = useIsFocused();
  const logo = pending && pending.source !== 'hangar' ? handlers.sourceLogo(pending.source) : null;
  if (logo) return <AppLogo logo={logo} size={34} />;
  return <View style={[styles.tile, { backgroundColor: superficie(theme, 0.8), borderColor: c.borderStrong }]}>
    {/* Sem app de origem, a marca do Assistente: gira enquanto a sugestão espera e assenta quando ela abre. */}
    {pending?.source === 'hangar' ? <HangarMark size={18} color={c.text} /> : <AssistantMark size={18} color={c.text} running={running} active={focused} breathe={false} halo={false} />}
  </View>;
}

/** O cartão de sugestão inteiro: de onde veio, o título, o porquê, a citação, a escolha e a barra de ações. */
/** `/home/<usuário>/x` como `~/x`; a própria pasta pessoal, `~/`. */
const homeShort = (path: string) => path.replace(/^\/(?:home|Users)\/[^/]+(?=\/|$)/, '~').replace(/^~$/, '~/');

export function SuggestionCard({ card, serverId, handlers, why }: {
  card: AssistantTaskSuggestion; serverId: string; handlers: SuggestionHandlers; why?: string;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const pending = usePendingOf(serverId, card.id);
  const when = pending ? pendingWhen(pending.at) : '';
  const meta = pending ? [pending.who, handlers.sourceName(pending.source), when].filter(Boolean) : [];
  const text = why ?? pending?.why ?? card.context;
  return <Collapse open={card.state !== 'hidden' || isAssistantCardSuperseded(card)} style={styles.fold}>
    <View style={[styles.card, { borderColor: c.border, backgroundColor: superficie(theme) }]}>
      <View style={styles.top}>
        <SourceTile pending={pending} handlers={handlers} running={card.state === 'open'} />
        <View style={styles.head}>
          <View style={styles.titleRow}>
            <Text style={styles.title}>{card.title}</Text>
            <StateBadge card={card} handlers={handlers} />
          </View>
          {meta.length ? <Text style={styles.meta} numberOfLines={1}>{meta.join(' · ')}</Text> : null}
        </View>
      </View>
      {text ? <Text selectable style={styles.why} numberOfLines={4}>{text}</Text> : null}
      {pending?.quote ? <View style={[styles.quote, { borderLeftColor: withAlpha(c.accent, 0.4), backgroundColor: withAlpha(theme.tokens.text.primary, 0.03) }]}>
        <Text selectable style={styles.quoteText} numberOfLines={3}>{pending.quote}</Text>
      </View> : null}
      <LaunchBlock card={card} handlers={handlers} dismissable />
    </View>
  </Collapse>;
}

const styles = StyleSheet.create((theme) => ({
  fold: { alignSelf: 'stretch' },
  card: { borderWidth: 1, borderRadius: theme.base.radius.lg, padding: theme.base.space[3], gap: theme.base.space[2] },
  top: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3] },
  tile: { width: 34, height: 34, borderRadius: theme.base.radius.md, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  head: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  titleRow: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', columnGap: theme.base.space[2], rowGap: theme.base.space[1] },
  title: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  meta: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  closeOff: { opacity: 0.35 },
  why: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  quote: { borderLeftWidth: 2, borderTopRightRadius: theme.base.radius.sm, borderBottomRightRadius: theme.base.radius.sm,
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
  quoteText: { fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
  launchWrap: { gap: theme.base.space[1.5], marginTop: theme.base.space[1] },
  launch: { borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  // Grade de duas colunas: cada campo com o nome em cima e o seletor embaixo.
  rows: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], padding: theme.base.space[3] },
  field: { flexBasis: '46%', flexGrow: 1, minWidth: 0, gap: theme.base.space[1] },
  fieldWide: { flexBasis: '100%' },
  fieldLabel: { paddingLeft: theme.base.space[0.5], fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium, color: theme.tokens.text.muted },
  token: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 38, borderWidth: 1,
    borderRadius: theme.base.radius.sm, paddingLeft: theme.base.space[2], paddingRight: theme.base.space[2] },
  tokenPlain: { backgroundColor: 'transparent', borderColor: 'transparent', paddingLeft: 0 },
  tokenIcon: { width: 18, height: 18, alignItems: 'center', justifyContent: 'center' },
  tokenText: { flex: 1, minWidth: 0, fontSize: theme.base.text.xs, color: theme.tokens.text.primary },
  tokenSub: { color: theme.tokens.text.muted },
  bar: { borderTopWidth: 1, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], gap: theme.base.space[2] },
  // A faixa de baixo do cartão solto: desfaz o respiro dele e acompanha os cantos.
  barFlush: { marginHorizontal: -theme.base.space[3], marginBottom: -theme.base.space[3], marginTop: theme.base.space[1],
    borderBottomLeftRadius: theme.base.radius.lg - 1, borderBottomRightRadius: theme.base.radius.lg - 1 },
  rowsFlush: { padding: 0 },
  status: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  buttons: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], width: '100%' },
  dismiss: { minHeight: 40, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center',
    justifyContent: 'center' },
  dismissText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  grow: { flexGrow: 1 },
  edited: { position: 'absolute', top: -3, right: -3, width: 9, height: 9, borderRadius: theme.base.radius.full, borderWidth: 2 },
  actions: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2] },
  // Linha própria: dividindo a linha com o link, o botão encolhia em vez de ocupar a largura toda.
  reset: { width: '100%', minHeight: 32, alignItems: 'center', justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  resetText: { fontSize: theme.base.text.xs },
  primary: { flexGrow: 1, minHeight: 40, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], alignItems: 'center', justifyContent: 'center' },
  primaryRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  primaryText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  error: { fontSize: theme.base.text.xs },
  badge: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], minHeight: 22, maxWidth: '100%', borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[2] },
  badgeText: { flexShrink: 1, fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  liveBox: { width: 8, height: 8, alignItems: 'center', justifyContent: 'center' },
  liveDot: { width: 7, height: 7, borderRadius: theme.base.radius.full },
  liveRing: { position: 'absolute' },
}));
