import { memo, useCallback, useEffect, useMemo, useRef, useState, type ComponentProps } from 'react';
import { AccessibilityInfo, ActivityIndicator, Alert, AppState, Keyboard, Platform, ScrollView, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import { useShallow } from 'zustand/react/shallow';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { chatStore } from '../stores/chat';
import { useServers } from '../stores/servers';
import { serverIdents } from '../stores/serverIdents';
import { useDemoCard } from '../features/demo/useDemoCard';
import { useSessions } from '../stores/sessions';
import { confirmFirstInput, readFirstInput, useNewConversation } from '../stores/newConversation';
import { ChatHeader } from './ChatHeader';
import { LoopChip } from './LoopChip';
import { RenameSuggestion } from './RenameSuggestion';
import { HandoffBand } from './HandoffBand';
import { CodexCommandsChip } from './LiveWork';
import { useActivity } from '../features/activity/useActivity';
import { useAgentSubagents } from '../features/activity/useAgentSubagents';
import { MessageList } from './MessageList';
import { pararTts } from './BubbleActions';
import { Composer } from './Composer';
import { ComposerDock, ComposerViewport } from './ComposerField';
import { flightRoute, SendFlightLayer } from './SendFlight';
import { ComposerStatusLine, type RepoPlace } from './ComposerStatusLine';
import { OrqFooter } from './OrqFooter';
import { TuiPill } from './TuiPill';
import { RecarregarPill } from './RecarregarPill';
import { MoreSheet } from './MoreSheet';
import { CallLoadContext, WorkDetailContext } from './tools/workDetail';
import { DescriptionSheet } from './DescriptionSheet';
import { PluginUi } from './PluginUi';
import { SessionVaultRequests } from '../features/vault/VaultRequests';
import { PairAccessRequestBanner, PairGuestCard } from '../features/pair/PairAccess';
import { SessionIntegrationRequests } from '../features/integrations/IntegrationRequests';
import { SessionOutboxRequests } from '../features/whatsapp/OutboxRequests';
import { AskReopenPill } from '../features/ask/AskReopenPill';
import { askDraftScope, readAskDraft } from '../features/ask/askDraft';
import { NightAskCountdown, useNightAsk } from '../features/night/NightAskCountdown';
import { OptionButtons } from './OptionButtons';
import { PendingPlan } from './PendingPlan';
import { listOnlyProblem, SessionProblem, showsSessionProblem } from './SessionProblem';
import { SessionPickerSheet } from './SessionPickerSheet';
import { useLiveVoice } from '../features/voice/liveVoiceStore';
import { useVoiceOrbShown, VoiceOrbSlot } from '../features/voice/VoiceOrbSlot';
import { PlanActions } from './PlanActions';
import { ensureAiConsent, hasAiConsent, requireAiConsent } from '../features/aiConsent/aiConsent';
import { askPayloadFromToolUse, canChooseSurface, directChat, setSessionDescription, codexSubagentState, fetchSessionsForServer, hasAgentIdentity, isOrq, linkedChildrenForParent, matchAgentSubagent, selectOptionForServer, submitSelectedForServer, interrupt, recarregarSessao, setModoExecucao, implementCodexPlan, setPermissionMode, projectSubagentActivity, reachedAgent, subagentEnded, subagentsRunning, isEmptyBand } from '@hangar/core';
import { agentIdentities, runningSubsApart, SUBAGENT_CLOCK_MS, subagentParents, subagentStatus } from '../features/activity/agentModel';
import { publishOpenSubagents } from '../stores/openSubagents';
import { useNow } from '../ui/useNow';
import { createEventProjection } from './eventProjection';
import { openingView } from './openingView';
import type { AgentRun, AskQuestionPayload, LivePage, Provider, SessionInfo, StateEvent, SubagentRun, VisualPair } from '@hangar/core';
import { useVisual } from '../features/visual/store';
import { useCoordinationBeta } from '../stores/coordinationBeta';
import * as m from '@hangar/core/src/paraglide/messages';
import { toast } from '../ui/Toast';
import { haptic } from '../ui/haptics';
import { useMods } from '../stores/mods';

// Tela de chat de uma sessão: histórico janelado + SSE ao vivo (store chat.ts).
// A conversa para antes da curva de baixo da caixa: senão o texto vaza pelos cantos arredondados.
const BORDA_DOCK = 20;
const NO_LIVE_PAGES: readonly LivePage[] = [];
const NO_VISUAL_PAIRS: readonly VisualPair[] = [];
const NO_SUBAGENTS: readonly SubagentRun[] = [];

// A prévia e o trabalho ao vivo mudam a cada token: assinados aqui, re-renderizam só a lista,
// não a tela com o Composer e o cabeçalho.
type LiveListProps = Omit<ComponentProps<typeof MessageList>, 'preview' | 'previewMd' | 'pensamento' | 'ferramenta' | 'livePages' | 'visualPairs' | 'messageRail' | 'hasOlder'>
  & { chat: ReturnType<typeof chatStore> };
function LiveMessageList({ chat, ...rest }: LiveListProps) {
  const preview = chat.use((s) => s.preview);
  const previewMd = chat.use((s) => s.previewMd);
  const pensamento = chat.use((s) => s.pensamento);
  const ferramenta = chat.use((s) => s.ferramenta);
  const hasOlder = chat.use((s) => !s.loading && !s.olderDone);
  const details = chat.use((s) => s.workDetails);
  const work = useMemo(() => ({ details, load: chat.loadWork }), [details, chat.loadWork]);
  const loads = chat.use((s) => s.callLoads);
  const calls = useMemo(() => ({ loads, load: chat.loadCall }), [loads, chat.loadCall]);
  // Antes do histórico inicial não há como saber se o transcript já traz o cartão.
  const livePages = chat.use((s) => (s.loading ? NO_LIVE_PAGES : s.livePages));
  const loading = chat.use((s) => s.loading);
  // A conversa aberta lê os prints uma vez; o SSE `visual` do chat pede a releitura.
  const visual = useVisual(rest.serverId ?? '', rest.sessionName ?? '');
  const visiblePairs = useMemo(() => {
    const pairs = visual.listing?.pairs;
    // Só com o fim da conversa na tela não há como saber de que turno cada par é.
    if (loading || !pairs?.length) return NO_VISUAL_PAIRS;
    if (!visual.dismissed?.length) return pairs;
    const hidden = new Set(visual.dismissed);
    const kept = pairs.filter((p) => !hidden.has(p.id));
    return kept.length ? kept : NO_VISUAL_PAIRS;
  }, [loading, visual.listing?.pairs, visual.dismissed]);
  return <WorkDetailContext.Provider value={work}><CallLoadContext.Provider value={calls}><MessageList {...rest} preview={preview} previewMd={previewMd} pensamento={pensamento} ferramenta={ferramenta} livePages={livePages}
    visualPairs={visiblePairs} messageRail hasOlder={hasOlder} coordinationEnabled /></CallLoadContext.Provider></WorkDetailContext.Provider>;
}
const MemoChatHeader = memo(ChatHeader);
const MemoComposer = memo(Composer);

export interface ChatBodyProps {
  serverId: string;
  name: string;
  askFallback?: string;
  onBack: () => void;
  deepStack: boolean;
  onOpenMore?: () => void;
  header?: 'phone' | 'tablet';
  onTogglePanel?: () => void;
  panelOpen?: boolean;
  maxReading?: number;
}

/**
 * A pergunta guardada ainda espera resposta. Respondida noutro aparelho com este fora do ar, ela fica no store sem
 * aviso de remoção; o estado da sessão, que volta na reconexão, é quem diz que ela passou: esperando outra coisa
 * (outra identidade), ela ficou para trás. A pergunta assíncrona do Codex espera com o turno rodando, e o servidor
 * a tira com um aviso próprio.
 */
function askPending(payload: AskQuestionPayload | null, state: StateEvent | null): boolean {
  if (!payload) return false;
  if (payload.provider === 'codex') return true;
  const asked = payload.interaction_id, waiting = state?.interaction_id;
  return state?.state === 'awaiting_input' && (asked == null || waiting == null || asked === waiting);
}

/**
 * Os botões de opção repetem a pergunta da folha só quando o estado é o mesmo pedido (mesma identidade). No Codex
 * eles são outro pedido (a aprovação de um comando, com a pergunta assíncrona pendente ao lado), e sem identidade
 * não há como saber: nos dois casos continuam à vista, para nunca esconder o único jeito de responder.
 */
function askCoversOptions(payload: AskQuestionPayload | null, state: StateEvent | null): boolean {
  return askPending(payload, state) && payload!.provider !== 'codex'
    && payload!.interaction_id != null && payload!.interaction_id === state?.interaction_id;
}

export function ChatBody({ serverId, name, askFallback, onBack, deepStack, onOpenMore, header = 'phone', onTogglePanel, panelOpen, maxReading }: ChatBodyProps) {
  const router = useRouter();
  const rota = `${serverId}::${name}`;
  const settingsSequence = useRef(0);
  const [settingsRequest, setSettingsRequest] = useState<{ route: string; which: 'mode' | 'account' | 'usage'; n: number } | null>(null);
  const openSettings = useCallback((which: 'mode' | 'account' | 'usage') => {
    setSettingsRequest({ route: rota, which, n: ++settingsSequence.current });
  }, [rota]);
  const openRepo = useCallback((which: RepoPlace) => {
    router.push(`/s/${encodeURIComponent(serverId)}/${encodeURIComponent(name)}/${which === 'files' ? 'files' : `git?tab=${which}`}` as never);
  }, [router, serverId, name]);
  const consumeSettingsRequest = useCallback((n: number) => {
    setSettingsRequest(current => current?.n === n ? null : current);
  }, []);
  useEffect(() => {
    setSettingsRequest(current => current && current.route !== rota ? null : current);
  }, [rota]);

  const chat = chatStore(serverId, name);
  const [servidorSumiu, setServidorSumiu] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  // `null` até o primeiro toque: a folha da descrição só monta quando é aberta.
  const [descriptionOpen, setDescriptionOpen] = useState<boolean | null>(null);
  const [descriptionBusy, setDescriptionBusy] = useState(false);
  const ownDescription = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.description?.trim() ?? '');
  // A rota da descrição é só do dono.
  const owner = useServers((s) => s.servers.some((x) => x.id === serverId && !x.invite && !x.removed));
  // Sem mods, a conversa passa sob o vidro; com eles, a lista precisa parar antes da faixa.
  const [dockH, setDockH] = useState(0);
  const [roomyComposer, setRoomyComposer] = useState(false);
  const [modsH, setModsH] = useState(0);
  // Pelo conteúdo, não só pela medida: espremidos pela caixa de mensagem, os mods podem medir 0 e a lista pularia.
  const modsVisible = useMods(s => s.visible);
  const modsShown = chat.use(s => modsVisible && !!s.pluginUi && (s.pluginUi.panes.length > 0 || !isEmptyBand(s.pluginUi.above)));
  const existe = useServers((s) => s.servers.some((x) => x.id === serverId));
  const ready = useServers((s) => s.ready);
  const retido = useRef(false); // só quem reteve solta; zera nos dois caminhos
  useEffect(() => {
    if (!ready) return; // SecureStore ainda não respondeu: nem julga, nem retém (final-r2, reg. 2)
    if (!useServers.getState().ensureActive(serverId)) {
      setServidorSumiu(true);
      return;
    }
    setServidorSumiu(false);
    chat.retain();
    retido.current = true;
    return () => {
      if (retido.current) {
        chat.release();
        retido.current = false;
      }
      // Conversa de fora usa a entrada do par como ativa; ao sair, a ativa volta a ser máquina própria.
      useServers.getState().ensureOwnActive();
    };
  }, [ready, serverId, name]);
  useEffect(() => {
    if (!ready || existe) return;
    setServidorSumiu(true);
    if (retido.current) {
      chat.release();
      retido.current = false;
    } // solta o SSE: senão ele reconecta contra o ativo NOVO (final-r2, reg. 1)
  }, [ready, existe]);

  const { events, eventsRevision } = chat.use(useShallow((s) => ({ events: s.events, eventsRevision: s.eventsRevision })));
  const projectEvents = useMemo(() => createEventProjection(), [chat]);
  const userMessages = useMemo(() => events.filter(reachedAgent).length, [events]);
  const stateEvent = chat.use((s) => s.stateEvent);
  const bufferingAnnounced = useRef(false);
  useEffect(() => {
    const buffering = !!stateEvent?.codex_buffering;
    if (buffering && !bufferingAnnounced.current && Platform.OS === 'ios') {
      AccessibilityInfo.announceForAccessibilityWithOptions(m.chat_codex_buffering(), { queue: true });
    }
    bufferingAnnounced.current = buffering;
  }, [stateEvent?.codex_buffering]);
  const turnSeen = chat.use((s) => s.turnSeen);
  // Mesma fonte do painel Atividade: um Agent em background devolve resultado na hora e só o fold
  // sabe que ele segue rodando.
  const transcriptActivity = useActivity(events, eventsRevision);
  const loading = chat.use((s) => s.loading);
  const openingEvents = chat.use((s) => s.opening);
  const error = chat.use((s) => s.error);
  const olderFailed = chat.use((s) => s.olderFailed);
  const olderLoading = chat.use((s) => s.olderLoading);
  const sseRecusado = chat.use((s) => s.sseRecusado);
  const pending = chat.use((s) => s.pending);
  // O mesmo painel que o Composer desenha: as mensagens dele saem da conversa enquanto esperam.
  const serverQueue = chat.use((s) => s.queuePanel) ?? null;
  const askOpen = chat.use((s) => s.askOpen);
  const askPayload = chat.use((s) => s.askPayload);
  const askPiId = chat.use((s) => s.askPiId);
  const askPiDismissed = chat.use((s) => s.askPiDismissed);

  // draft devolvido pelo cancelar do picker (Task 3)
  const [draft, setDraft] = useState<{ route: string; text: string } | null>(null);
  // Pendente devolvido pelo Parar/cancelar. Objeto novo a cada devolução: o mesmo texto duas vezes
  // ainda é adotado; o Composer avisa quando adotou e ele sai daqui.
  const [returned, setReturned] = useState<{ route: string; value: { text: string } } | null>(null);
  const firstAttempt = useNewConversation((s) => s.attempts[serverId]);
  const firstBusy = useNewConversation((s) => !!s.busy[serverId]);
  const firstIssue = useNewConversation((s) => s.issues[serverId]);
  const firstInput = firstAttempt?.sessionName === name ? firstAttempt : null;
  const handedOff = useRef<string | null>(null);
  const [handoffError, setHandoffError] = useState<{ route: string; text: string } | null>(null);
  useEffect(() => {
    if (!ready) return;
    try {
      const snapshot = readFirstInput(serverId, name);
      if (!snapshot) { handedOff.current = null; return; }
      if (snapshot.phase === 'sent') {
        setDraft((current) => current?.route === rota ? null : current);
        if (!firstBusy) confirmFirstInput(snapshot.id);
      } else if (handedOff.current !== `${rota}:${snapshot.id}`) {
        handedOff.current = `${rota}:${snapshot.id}`;
        setDraft({ route: rota, text: snapshot.text });
      }
      setHandoffError(null);
    } catch {
      setHandoffError({ route: rota, text: m.nova_conversa_resultado_salvar_erro() });
    }
  }, [ready, serverId, name, rota, firstAttempt, firstBusy]);
  const [aviso, setAviso] = useState('');
  const avisoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  function mostrarAviso(e: unknown) {
    const msg = e instanceof Error ? e.message : typeof e === 'string' ? e : m.comum_falha_envio_opcao();
    setAviso(msg);
    if (avisoTimer.current) clearTimeout(avisoTimer.current);
    avisoTimer.current = setTimeout(() => setAviso(''), 8000);
  }
  useEffect(() => {
    if (askFallback) mostrarAviso(m.native_ask_fallback());
    return () => { if (avisoTimer.current) clearTimeout(avisoTimer.current); };
  }, [askFallback, serverId, name]);

  // Sem SSE adicional: a abertura e a linha do Codex vêm da lista ao vivo; a leitura avulsa cobre a lista em falha.
  const rowsProvider = useSessions((s) => s.rows.find((r) => r.serverId === serverId && r.name === name)?.provider ?? null) as Provider | null;
  const [fetchedSession, setFetchedSession] = useState<SessionInfo | null | undefined>(undefined);
  // Só os campos que a tela lê: a linha inteira muda de identidade a cada publicação da lista.
  const listSession = useSessions(useShallow((s) => {
    const r = s.rows.find((x) => x.serverId === serverId && x.name === name);
    return r ? { name: r.name, provider: r.provider, tracked: r.tracked, state: r.state, problema: r.problema, startup_steps: r.startup_steps,
      label: r.label, question: r.question, guest_kind: r.guest_kind, headless: r.headless, ask_form: r.ask_form,
      orq_arbiter: r.orq_arbiter, bench_env: r.bench_env, cwd: r.cwd } : null;
  }));
  const listLive = useSessions((s) => !!s.byServer?.some((b) => b.server.id === serverId && b.loaded && !b.error));
  const liveCodex = listLive && listSession?.provider === 'codex' ? listSession : null;
  const sessionKey = `${serverId}\n${name}`;
  const currentSession = fetchedSession === undefined ? listSession : fetchedSession;
  const codexPreThread = currentSession?.provider === 'codex' && currentSession.tracked === false;
  // A linha sumir da lista não é troca de agente: só um provedor conhecido diferente pede outra leitura. A linha que
  // volta depois de uma leitura sem a sessão também pede (`epoch`), senão o chat ficaria como encerrado.
  const knownProvider = useRef({ key: sessionKey, provider: rowsProvider, missing: false, epoch: 0 });
  if (knownProvider.current.key !== sessionKey) {
    knownProvider.current = { key: sessionKey, provider: rowsProvider, missing: false, epoch: 0 };
  } else if (rowsProvider) {
    const back = knownProvider.current.missing && fetchedSession === null;
    knownProvider.current = { ...knownProvider.current, provider: rowsProvider, missing: false,
      epoch: knownProvider.current.epoch + (back ? 1 : 0) };
  } else {
    knownProvider.current.missing = true;
  }
  const followedProvider = rowsProvider ?? knownProvider.current.provider;
  const reappeared = knownProvider.current.epoch;
  // Fora da lista por ~2 s confirma com uma leitura: a sessão fechada em outro lugar mostra "encerrada", e a piscada
  // rápida da lista não relê.
  const leftList = rowsProvider === null && knownProvider.current.provider !== null;
  const [absentConfirmed, setAbsentConfirmed] = useState(0);
  useEffect(() => {
    if (!leftList) return;
    const timer = setTimeout(() => setAbsentConfirmed((n) => n + 1), 2000);
    return () => clearTimeout(timer);
  }, [leftList, sessionKey]);
  // Vale quem escreveu por último: a linha ao vivo que muda ou a leitura avulsa começada depois dela. "Encerrada" só
  // sai com outra leitura.
  const live = useRef({ row: liveCodex, changes: 0 });
  useEffect(() => {
    live.current.row = liveCodex;
    if (!liveCodex) return;
    live.current.changes++;
    setFetchedSession((current) => (current === null ? null : liveCodex));
  }, [liveCodex]);
  // Relida também quando o provedor da lista muda: a troca de agente faz a sessão Claude virar Codex.
  useEffect(() => {
    if (!ready || servidorSumiu) return;
    setFetchedSession(undefined);
    let alive = true;
    let active = (AppState.currentState ?? 'active') === 'active';
    let generation = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = (ms: number) => { clearTimeout(timer); timer = setTimeout(tick, ms); };
    // Com a lista ao vivo não há rede: só adota a linha dela. Se a última leitura discorda dela, uma das duas é velha: relê.
    let disputed = false;
    const tick = () => {
      const row = live.current.row;
      if (!row || disputed) { void refresh(); return; }
      setFetchedSession(row);
      schedule(5000);
    };
    const refresh = async () => {
      if (!alive || !active) return;
      const server = useServers.getState().servers.find((s) => s.id === serverId);
      if (!server) return;
      const g = generation;
      const changes = live.current.changes;
      try {
        const all = await fetchSessionsForServer(server);
        if (!alive || !active || g !== generation) return;
        if (changes !== live.current.changes) { schedule(5000); return; }
        const hit = all.find((s) => s.name === name);
        const row = live.current.row;
        disputed = !!hit && !!row && (hit.tracked === false) !== (row.tracked === false);
        setFetchedSession(hit ?? null);
        if (hit?.provider === 'codex') schedule(hit.tracked === false && !live.current.row ? 2000 : 5000);
      } catch {
        if (alive && active && g === generation) {
          console.warn('fetchSessionsForServer falhou');
          schedule(5000);
        }
      }
    };
    const subscription = AppState.addEventListener('change', (state) => {
      const next = state === 'active';
      if (next === active) return;
      active = next;
      generation++;
      clearTimeout(timer);
      if (active) void refresh();
    });
    void refresh();
    return () => {
      alive = false;
      clearTimeout(timer);
      subscription.remove();
    };
  }, [ready, servidorSumiu, serverId, name, followedProvider, reappeared, absentConfirmed]);
  const provider: Provider | null = codexPreThread ? 'codex' : rowsProvider ?? fetchedSession?.provider ?? null;
  const agentConversation = useMemo(() => events.find(event => event.kind !== 'notice' && !event.id.startsWith('queued-'))?.id,
    [events, eventsRevision]);
  // Com a conversa carregada, a conta é a dos agentes rodando dela e dos subagentes à parte (os mesmos da gaveta Agentes); antes, a da lista.
  const listSubagents = useSessions(useShallow((s) => {
    const r = s.rows.find((x) => x.serverId === serverId && x.name === name);
    return { subagents_running: r?.subagents_running, subagents_since: r?.subagents_since };
  }));
  // A lista também liga a busca: o subagente de fundo pode rodar sem agente aberto no transcript.
  const subagentsFetch = transcriptActivity.agents.some(agent => agent.kind === 'agent' && (provider === 'codex' || agent.running))
    || Object.keys(stateEvent?.codex_subagents ?? {}).length > 0 || (listSubagents.subagents_running ?? 0) > 0;
  const agentSubagents = useAgentSubagents(serverId, name, subagentsFetch, agentConversation, provider === 'codex', stateEvent?.codex_subagents);
  const activity = useMemo(() => provider === 'codex' ? projectSubagentActivity(transcriptActivity, agentSubagents.subs, undefined, stateEvent?.codex_subagents) : transcriptActivity,
    [provider, transcriptActivity, agentSubagents.subs, stateEvent?.codex_subagents]);
  const agentIds = useMemo(() => agentIdentities(events), [events, eventsRevision]);
  // Casar agente e subagente compara prompts inteiros: uma vez por agente. Só um subagente que ainda pode rodar pede
  // o pai de todos; sem ele, bastam os agentes rodando.
  const agentMatches = useMemo(() => {
    const matches = new Map<AgentRun, SubagentRun | undefined>();
    if (!agentSubagents.loaded) return matches;
    const ids = provider === 'codex' ? undefined : agentIds;
    const anyOpen = agentSubagents.subs.some((run) => subagentStatus(run, true, 0) === 'running');
    for (const agent of activity.agents) {
      if (anyOpen || agent.running) matches.set(agent, matchAgentSubagent(agentSubagents.subs, agent, ids));
    }
    return matches;
  }, [activity, provider, agentSubagents.loaded, agentSubagents.subs, agentIds]);
  const agentesRodando = useMemo(() => activity.agents.filter(agent => agent.running && (provider !== 'codex'
    ? !(agentSubagents.loaded && subagentEnded(agentMatches.get(agent), agent.waiting, hasAgentIdentity(agent, agentIds)))
    : codexSubagentState(stateEvent?.codex_subagents, agent.agentId, agent.agentPath)?.state === 'running'
      || (agentSubagents.loaded && agentMatches.get(agent)?.state === 'running'))),
  [activity, provider, agentSubagents.loaded, agentMatches, stateEvent?.codex_subagents, agentIds]);
  // O mesmo relógio da gaveta: o subagente que parou de escrever vira silencioso e sai da conta junto com ela.
  // Só corre com algum subagente que o tempo ainda pode virar (sem sinal de fim, horário de "infinito" o mostra silencioso).
  const subagentClock = useNow(agentSubagents.loaded
    && agentSubagents.subs.some((run) => subagentStatus(run, null, Number.POSITIVE_INFINITY) === 'silent'), SUBAGENT_CLOCK_MS);
  // Os subagentes que a gaveta lista à parte: rodando no disco e sem agente rodando que já os represente.
  const subsApart = useMemo(() => {
    if (!agentSubagents.loaded) return NO_SUBAGENTS;
    const parents = subagentParents(activity.agents, (agent) => agentMatches.get(agent));
    const now = subagentClock;
    const rows = agentSubagents.subs.map((run) => ({ run, status: subagentStatus(run, parents.get(run.agentId) ?? null, now) }));
    const shown = new Set(agentesRodando.map((agent) => agentMatches.get(agent)?.agentId));
    const apart = runningSubsApart(rows, shown);
    return apart.length ? apart.map((row) => row.run) : NO_SUBAGENTS;
  }, [activity, agentSubagents.loaded, agentSubagents.subs, agentMatches, agentesRodando, subagentClock]);
  // Sem o começo de algum, o mais antigo é desconhecido: o mesmo corte do servidor no campo da lista.
  const localSubagentsSince = useMemo(() => {
    const starts = [...agentesRodando.map((agent) => agent.ts), ...subsApart.map((run) => Date.parse(run.startedAt) / 1000)];
    return starts.length && starts.every((ts): ts is number => !!ts) ? Math.min(...starts) : null;
  }, [agentesRodando, subsApart]);
  const subagentsCount = agentesRodando.length + subsApart.length;  // Com a busca ligada, a conversa só vale depois dos subagentes lidos: antes disso o indicador seguiria a lista.
  const conversationLoaded = !loading && !error && (!subagentsFetch || agentSubagents.loaded);
  const sessionState = stateEvent?.state ?? listSession?.state;
  // Só valores estáveis nas dependências: evento novo não troca o objeto e não redesenha o cabeçalho.
  const subagents = useMemo(() => subagentsRunning({ ...listSubagents, state: sessionState },
    { loaded: conversationLoaded, count: subagentsCount, since: localSubagentsSince }),
  [listSubagents, sessionState, conversationLoaded, subagentsCount, localSubagentsSince]);
  // A linha, a aba e a marca desta sessão seguem a mesma conta enquanto a conversa está aberta.
  const [subagentsOwner] = useState(() => ({}));
  useEffect(() => {
    publishOpenSubagents({ serverId, name }, { loaded: conversationLoaded, count: subagentsCount, since: localSubagentsSince }, subagentsOwner);
  }, [serverId, name, conversationLoaded, subagentsCount, localSubagentsSince, subagentsOwner]);
  useEffect(() => () => publishOpenSubagents({ serverId, name }, null, subagentsOwner), [serverId, name, subagentsOwner]);
  // A mesma lista enquanto nenhum subagente muda: evento comum não redesenha os grupos deles na conversa.
  const agentRunsKey = JSON.stringify(activity.agents.map((agent) => [agent.id, agent.running, agent.waiting, agent.description, agent.subagentType, agent.model, agent.agentPath,
    agent.agentId ?? agentIds.get(agent.id)]));
  const agentRuns = useMemo(() => activity.agents.map((agent) => ({ ...agent, agentId: agent.agentId ?? (provider === 'codex' ? undefined : agentIds.get(agent.id)) })),
    [agentRunsKey, provider]);
  // Com todos parados, uma leitura só traz os números finais dos grupos; até ela chegar, valem os da última.
  const settledSubagents = useAgentSubagents(serverId, name, !subagentsFetch && agentRuns.filter((agent) => agent.kind === 'agent').length > 1,
    agentConversation, provider === 'codex', undefined, false);
  const { subs, error: subagentsError, loaded: subagentsLoaded, retry: retrySubagents } = subagentsFetch ? agentSubagents : settledSubagents;
  const lastSubs = useRef({ conversation: agentConversation, subs: NO_SUBAGENTS });
  if (subagentsLoaded) lastSubs.current = { conversation: agentConversation, subs };
  const shownSubs = subagentsLoaded || lastSubs.current.conversation !== agentConversation ? subs : lastSubs.current.subs;
  const agentData = useMemo(() => ({ subs: shownSubs, error: subagentsError, retry: retrySubagents }), [shownSubs, subagentsError, retrySubagents]);
  const { queuePanel, pendingAsk, proposedPlan, replyPlan } = useMemo(
    () => projectEvents(events, eventsRevision, provider, serverQueue),
    [projectEvents, events, eventsRevision, provider, serverQueue],
  );
  // As filhas ligadas, quando a Nova coordenação esconde as falas internas. Lido só quando o fim da conversa chega: a resposta tardia
  // dela não tira da tela o que já apareceu.
  const hiddenChildren = useMemo(() => {
    const s = useCoordinationBeta.getState();
    if (!s.enabledByServer[serverId] || s.showAllBySession[rota]) return null;
    const idents = serverIdents(useServers.getState().servers);
    return new Set(linkedChildrenForParent(useSessions.getState().rows, { serverId, serverIdent: idents.get(serverId) ?? null, name }, idents)
      .map((child) => child.displayName));
  }, [openingEvents, serverId, rota, name]);
  // Só a lista desenha o fim da conversa; o resto da tela segue esperando a cauda inteira.
  const opening = useMemo(() => openingView(openingEvents, { pending, serverQueue, provider, hiddenChildren }),
    [openingEvents, pending, serverQueue, provider, hiddenChildren]);
  const orq = isOrq({ provider });
  // Par em "ver e mandar recado": a conversa é de outra pessoa e só se acompanha.
  // O nível segue a linha da lista quando ela existe: a leitura avulsa fica velha quando o dono libera ou baixa o acesso.
  const ofBench = !!(listSession ? listSession.bench_env : currentSession?.bench_env);
  const soLeitura = ofBench || (listSession ? listSession.guest_kind : currentSession?.guest_kind) === 'pair';
  const wasPreThread = useRef(false);
  useEffect(() => {
    if (wasPreThread.current && currentSession?.tracked) chat.retry();
    wasPreThread.current = codexPreThread;
  }, [codexPreThread, currentSession?.tracked, chat]);

  // A lista alimenta provedor, pergunta e pasta desta tela; a gaveta fechada não a segura mais.
  useEffect(() => useSessions.getState().retain(), []);

  // O "Ouvir" das bolhas toca num player de módulo; sair da conversa cala a voz.
  useEffect(() => () => pararTts(), []);

  // abrir a folha quando o store pedir
  useEffect(() => {
    if (!askOpen || ofBench) return;
    // No Android a pergunta é um painel, e só a folha nativa tirava o foco da caixa: o texto digitado iria para trás dela.
    if (Platform.OS === 'android') Keyboard.dismiss();
    router.push(`/s/${serverId}/${name}/ask` as never);
  }, [askOpen, ofBench, serverId, name, router]);

  // Pi/Kimi: pergunta vem como tool_use, não como SSE ask_question
  useEffect(() => {
    const q = pendingAsk;
    if (!q) {
      if (askPiId) chat.markAskDismissed();
      return;
    }
    if (ofBench || askOpen || askPiDismissed === q.id) return;
    const payload = askPayloadFromToolUse(q, provider as Provider);
    if (!payload) {
      console.warn('ask: payload inesperado', q.tool_input);
      return;
    }
    chat.openAsk(payload, q.id);
  }, [pendingAsk, provider, askOpen, askPiId, askPiDismissed, ofBench, chat]);

  // A pergunta da lista (fora do quadro ou segurada pelo plugin) abre o passo a passo na hora, com o ID do
  // formulário: responde pelo `/answer` sem esperar o stream. Uma vez por formulário, para fechar não reabrir.
  const listForm = currentSession?.ask_form;
  const listFormOpened = useRef<string | null>(null);
  useEffect(() => {
    const id = listForm?.interaction_id;
    if (ofBench || !listForm?.questions?.length || !id || listFormOpened.current === id) return;
    // Visto antes de decidir: o formulário que o stream já abriu (e foi respondido) não reabre pela lista atrasada.
    listFormOpened.current = id;
    if (askOpen || askPayload?.interaction_id === id) return;
    chat.openAsk(listForm);
  }, [listForm, askOpen, askPayload, ofBench, chat]);

  // quem responde: OptionButtons quando awaiting_input com question/options e sem a folha da mesma pergunta (aberta
  // ou na pílula que a reabre); senão os botões repetiriam só a pergunta que a tela do terminal mostra.
  const showOptions = !!(!ofBench && !askOpen && !askCoversOptions(askPayload, stateEvent) && stateEvent?.state === 'awaiting_input' && stateEvent.question && stateEvent.options?.length);
  const optionKey = JSON.stringify([serverId, name, showOptions, stateEvent?.interaction_id ?? [stateEvent?.question, stateEvent?.options]]);
  const optionScope = useRef({ key: optionKey, generation: 0 });
  if (optionScope.current.key !== optionKey) {
    optionScope.current = { key: optionKey, generation: optionScope.current.generation + 1 };
  }
  const optionRequest = optionScope.current;
  const optionsMounted = useRef(true);
  const liveOptionKey = () => {
    const live = chat.use.getState();
    return JSON.stringify([
      serverId, name, !live.askOpen && !askCoversOptions(live.askPayload, live.stateEvent) && live.stateEvent?.state === 'awaiting_input'
        && !!live.stateEvent.question && !!live.stateEvent.options?.length,
      live.stateEvent?.interaction_id ?? [live.stateEvent?.question, live.stateEvent?.options],
    ]);
  };
  const optionCurrent = () => optionsMounted.current && optionScope.current === optionRequest && liveOptionKey() === optionKey;
  useEffect(() => {
    optionsMounted.current = true;
    const unsubscribe = chat.use.subscribe(() => {
      const key = liveOptionKey();
      if (optionScope.current.key !== key) {
        optionScope.current = { key, generation: optionScope.current.generation + 1 };
      }
    });
    return () => { unsubscribe(); optionsMounted.current = false; };
  }, [chat, serverId, name]);
  const optionErrorMessage = (e: unknown) => {
    const msg = e instanceof Error ? e.message : m.comum_falha_envio_opcao();
    return (e as { status?: number })?.status || /^\d{3}: /.test(msg) ? msg : `${m.native_action_uncertain()} ${msg}`;
  };
  const optionError = (e: unknown) => {
    if (optionCurrent()) mostrarAviso(optionErrorMessage(e));
  };
  // Cada ação copia o servidor da rota no toque: removido vira aviso, nunca cai no ativo.
  const destino = () => useServers.getState().servers.find((s) => s.id === serverId);
  const handleSelectOption = async (n: number, interactionId: string | null | undefined, text?: string) => {
    // A resposta escrita à mão vai para o agente; só o número da opção não leva conteúdo.
    if (text && !hasAiConsent() && !(await ensureAiConsent())) return;
    if (!optionCurrent()) return;
    const target = destino();
    if (!target) return mostrarAviso(m.chat_servidor_removido());
    try { await selectOptionForServer(target, name, n, interactionId, text); }
    catch (e) {
      // O cartão do plano mantém a recusa junto do rascunho até trocar de pedido.
      if (stateEvent?.claude_plan_pending) throw new Error(optionErrorMessage(e));
      optionError(e);
    }
  };
  // Escolha múltipla: as marcadas já foram para o terminal, aqui só confirma.
  const handleSubmitOptions = async (interactionId: string | null | undefined) => {
    if (!optionCurrent()) return;
    const target = destino();
    if (!target) return mostrarAviso(m.chat_servidor_removido());
    try { await submitSelectedForServer(target, name, interactionId); }
    catch (e) { optionError(e); }
  };
  // Resposta que chega depois de a rota trocar de conversa não mexe na conversa nova.
  const rotaAtual = useRef(rota);
  rotaAtual.current = rota;
  // Um objeto por toque: a resposta de um Parar antigo só libera a trava que ela mesma criou.
  const stopEmVoo = useRef<{ rota: string } | null>(null);
  const [stopVivo, setStopVivo] = useState<{ rota: string } | null>(null);
  const stopping = stopVivo?.rota === rota;
  const handleStop = useCallback(() => {
    if (stopEmVoo.current?.rota === rota) return;
    const target = destino();
    if (!target) return mostrarAviso(m.chat_servidor_removido());
    const tok = { rota };
    stopEmVoo.current = tok;
    setStopVivo(tok);
    // O Claude Code mantém a mensagem enfileirada no campo dele ao interromper: ela volta para o
    // composer (editável) e o segundo Esc limpa o terminal. Sem pendente, interrupção simples.
    const cur = chat.use.getState().pending;
    const last = cur.length ? cur[cur.length - 1] : null;
    void interrupt(name, !!last, target)
      .then(() => {
        if (!last || !chat.use.getState().pending.some((p) => p.id === last.id)) return;
        chat.use.setState((live) => ({ pending: live.pending.filter((p) => p.id !== last.id) }));
        // Só depois do Esc confirmado: com falha a mensagem segue na fila e voltaria em dobro.
        setReturned({ route: rota, value: { text: last.text } });
      })
      .catch((e) => {
        if (rotaAtual.current === rota) mostrarAviso(e);
      })
      .finally(() => {
        if (stopEmVoo.current !== tok) return;
        stopEmVoo.current = null;
        setStopVivo(null);
      });
  }, [rota, name, chat, serverId]);
  const isOpenCode = currentSession?.provider === 'opencode';
  // O chat do OpenCode é sempre pelo servidor, e o estado dele diz `headless` mesmo com o terminal aberto: quem sabe do
  // terminal é a linha da lista.
  const semTerminal = !!(isOpenCode ? listSession?.headless ?? currentSession?.headless : stateEvent?.headless ?? currentSession?.headless);
  // Codex com terminal fica fora: o servidor recusa o reinício dele.
  const recarregavel = !soLeitura && (currentSession?.provider === 'claude' || (currentSession?.provider === 'codex' && semTerminal));
  // Só o stream da sessão diz `dead`: aí não há para quem escrever, o composer vira o aviso.
  const dead = stateEvent?.state === 'dead';
  const modsCanMount = !servidorSumiu && !codexPreThread && !dead && fetchedSession !== null;
  const canWrite = modsCanMount && !orq && !soLeitura;
  // Com a orbe da voz acima do campo a conversa acaba antes dela, em vez de passar por baixo.
  const voiceShown = useVoiceOrbShown();
  const overlayH = voiceShown || modsH > 0 || modsShown && modsCanMount ? 0 : dockH;
  useEffect(() => {
    if (servidorSumiu) return;
    return useLiveVoice.getState().registerChat({ serverId, name,
      terminal: !!currentSession && !orq && !semTerminal && !soLeitura && !dead && !codexPreThread });
  }, [serverId, name, servidorSumiu, currentSession, orq, semTerminal, soLeitura, dead, codexPreThread]);
  const [recarregando, setRecarregando] = useState(false);
  const recarregarBloqueado = stateEvent?.state !== 'idle' || recarregando;
  const recarregar = () => {
    if (recarregando) return;
    const target = destino();
    if (!target) return mostrarAviso(m.chat_servidor_removido());
    setRecarregando(true);
    void recarregarSessao(name, target).catch((e) => mostrarAviso(e)).finally(() => setRecarregando(false));
  };
  // A troca reinicia o processo, então pergunta antes; a do OpenCode só abre ou fecha o terminal.
  const modoTrocavel = canChooseSurface(currentSession?.provider ?? '');
  const [trocandoModo, setTrocandoModo] = useState(false);
  const trocandoModoRef = useRef(false);
  const modoBloqueado = (!isOpenCode && stateEvent?.state !== 'idle') || trocandoModo;
  const trocarModo = () => {
    if (modoBloqueado) return;
    const paraTerminal = semTerminal;
    const label = paraTerminal ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal();
    const msg = paraTerminal ? m.modo_confirmar_terminal_msg() : m.modo_confirmar_sem_terminal_msg();
    const trocar = () => {
      if (trocandoModoRef.current) return;
      const target = destino();
      if (!target) return mostrarAviso(m.chat_servidor_removido());
      trocandoModoRef.current = true;
      setTrocandoModo(true);
      const progresso = toast.progress(m.modo_trocando());
      void setModoExecucao(name, paraTerminal, target)
        // Diz o modo que ficou: Codex adormecido acorda no terminal mesmo pedindo o contrário.
        .then((r) => { toast.ok(r.terminal ? m.modo_trocado_terminal() : m.modo_trocado_sem_terminal()); })
        .catch((e) => { haptic.error(); mostrarAviso(e); })
        .finally(() => { toast.dismiss(progresso); trocandoModoRef.current = false; setTrocandoModo(false); });
    };
    if (isOpenCode) return trocar();
    Alert.alert(label, msg, [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: label, onPress: () => {
        // O estado pode ter mudado com a confirmação aberta.
        if (trocandoModoRef.current) return;
        if (chat.use.getState().stateEvent?.state !== 'idle') return mostrarAviso(m.modo_so_ociosa());
        trocar();
      } },
    ]);
  };
  const handleCancelOptions = async () => {
    if (!optionCurrent()) return;
    const target = destino();
    if (!target) return mostrarAviso(m.chat_servidor_removido());
    const cur = chat.use.getState().pending;
    const last = cur.length ? cur[cur.length - 1] : null;
    try {
      await interrupt(name, !!last, target);
      if (last && chat.use.getState().pending.some((p) => p.id === last.id)) {
        chat.use.setState((live) => ({ pending: live.pending.filter((p) => p.id !== last.id) }));
        setReturned({ route: rota, value: { text: last.text } });
      }
    } catch (e) { optionError(e); }
  };
  const headless = stateEvent?.headless ?? directChat(currentSession?.provider, currentSession?.headless);
  // Plano à espera de decisão: o do Codex vem marcado na resposta; no Claude sem terminal em modo
  // plano ninguém pergunta "implementar?", então a última resposta do turno é o plano.
  const decidablePlan = useMemo(() => {
    if (provider === 'codex') return proposedPlan;
    if (provider === 'claude' && headless && stateEvent?.claude_permission_mode === 'plan' && stateEvent.state === 'idle') {
      return replyPlan;
    }
    return null;
  }, [provider, headless, proposedPlan, replyPlan, stateEvent?.claude_permission_mode, stateEvent?.state]);
  // O plano atual depois do aviso: outro cliente pode ter trocado o plano enquanto ele estava aberto.
  const decidablePlanRef = useRef(decidablePlan);
  decidablePlanRef.current = decidablePlan;
  const implementPlan = async (plan: string) => {
    const chosen = decidablePlan;
    // Antes de tirar do modo plano: recusar o aviso não pode deixar a sessão fora dele sem nada enviado.
    if (!hasAiConsent()) await requireAiConsent();
    const live = chat.use.getState();
    const current = decidablePlanRef.current;
    if (live.stateEvent?.state !== 'idle' || !chosen || plan !== chosen.plan || !current || current.id !== chosen.id || current.plan !== plan) {
      throw new Error(m.chat_plan_indisponivel());
    }
    const target = destino();
    if (!target) throw new Error(m.chat_servidor_removido());
    if (provider === 'codex') {
      await implementCodexPlan(name, target);
      return;
    }
    await setPermissionMode(name, live.stateEvent?.claude_previous_non_plan || 'acceptEdits', target);
    try {
      await chat.send(m.chat_plan_pedido());
    } catch (err) {
      // Pedido não saiu: a sessão não pode ficar fora do modo plano sem ter implementado nada.
      try {
        await setPermissionMode(name, 'plan', target);
      } catch (revertErr) {
        console.warn('plan: revert to plan mode failed', name, revertErr);
        throw new Error(m.native_plan_send_failed_stuck({ reason: err instanceof Error ? err.message : String(err) }));
      }
      throw err;
    }
  };
  // No modo noite, a pergunta com prazo mostra quanto falta mesmo quando a resposta é por letras, sem opções para tocar.
  const nightAsk = useNightAsk(serverId, name);
  // O plano vem antes das ações: a pessoa lê o que vai aprovar. Sem ações, fica só o plano.
  const planPending = stateEvent?.claude_plan_pending;
  const actionablePlan = ofBench ? null : decidablePlan;
  const demoCard = useDemoCard(serverId, name, stateEvent, askOpen, events.at(-1));
  const optionsSlot = showOptions || planPending || actionablePlan || aviso || nightAsk || demoCard ? (
    <View style={styles.slot}>
      {nightAsk ? <NightAskCountdown serverId={serverId} name={name} /> : null}
      {planPending ? (
        <PendingPlan key={planPending.tool_use_id ?? undefined} {...planPending}
                     {...(showOptions ? { options: stateEvent!.options!, question: stateEvent!.question!, interactionId: stateEvent!.interaction_id,
                                          onSelect: handleSelectOption, onCancel: handleCancelOptions } : {})} />
      ) : null}
      {actionablePlan && !planPending ? (
        <PlanActions key={actionablePlan.id} plan={actionablePlan.plan} onImplement={implementPlan}
                     disabled={stateEvent?.state !== 'idle' || pending.length > 0} />
      ) : null}
      {showOptions && !planPending ? (
        <OptionButtons key={optionRequest.generation} question={stateEvent!.question!} options={stateEvent!.options!} interactionId={stateEvent!.interaction_id} onSelect={handleSelectOption} onCancel={handleCancelOptions} onSubmit={handleSubmitOptions} />
      ) : null}
      {aviso ? <Text style={styles.aviso} accessibilityRole="alert">{aviso}</Text> : null}
      {demoCard}
    </View>
  ) : undefined;
  // Antes da thread o SSE da conversa ainda não publica o problema; a lista sim.
  const problem = codexPreThread ? currentSession.problema : stateEvent?.problema ?? listOnlyProblem(listSession?.problema);
  const problemDetail = codexPreThread ? null : stateEvent?.problema_detalhe;
  // Mesma condição que monta o Composer (e o painel "Na fila" dentro dele), com mensagem esperando.
  const queuePanelShown = !codexPreThread && fetchedSession != null && !dead && !orq && !soLeitura && queuePanel.entries.length > 0;

  const onHome = useCallback(() => router.dismissTo('/'), [router]);
  const onMore = useCallback(() => {
    if (onOpenMore) onOpenMore();
    else setMoreOpen(true);
  }, [onOpenMore]);
  const onTitlePress = useCallback(() => setPickerOpen(true), []);
  const descriptionEditable = owner && !soLeitura && !orq;
  const openDescription = useCallback(() => setDescriptionOpen(true), []);
  const saveDescription = useCallback((text: string) => {
    const server = useServers.getState().servers.find((x) => x.id === serverId);
    if (!server) return;
    setDescriptionBusy(true);
    setSessionDescription(server, name, text)
      .then(() => { haptic.success(); setDescriptionOpen(false); })
      .catch((e: unknown) => toast.erro(m.session_description_save_failed({ error: e instanceof Error ? e.message : String(e) })))
      .finally(() => setDescriptionBusy(false));
  }, [serverId, name]);
  const onAbrirAgentes = useCallback(() => router.push(`/s/${serverId}/${name}/activity` as never), [router, serverId, name]);
  const onOpenAgent = useCallback((agentId?: string, title = '') => router.push((agentId
    ? `/s/${serverId}/${name}/activity?agent=${encodeURIComponent(agentId)}&title=${encodeURIComponent(title)}` : `/s/${serverId}/${name}/activity`) as never), [router, serverId, name]);
  const loopStatus = stateEvent?.loop_status;
  const loopIter = stateEvent?.loop_iter;
  const loopMax = stateEvent?.loop_max;
  const chipLoop = useMemo(() => loopStatus ? (
    <LoopChip status={loopStatus} iter={loopIter} max={loopMax}
              onPress={() => router.push(`/s/${serverId}/${name}/loop` as never)} />
  ) : null, [loopStatus, loopIter, loopMax, router, serverId, name]);
  const onReturnedAdopted = useCallback(() => setReturned((cur) => (cur?.route === rota ? null : cur)), [rota]);

  // O menu sai deste chat antes de empurrar outro destino.
  return (
    <>
      <MemoChatHeader
        name={name}
        state={codexPreThread ? currentSession.state : stateEvent?.state ?? null}
        onBack={onBack}
        onHome={deepStack ? onHome : undefined}
        onMore={onMore}
        onTitlePress={onTitlePress}
        chipLoop={chipLoop}
        subagents={subagents}
        onSubagents={onAbrirAgentes}
        header={header}
        onTogglePanel={onTogglePanel}
        panelOpen={panelOpen}
        onEditDescription={descriptionEditable ? openDescription : undefined}
      />
      <MoreSheet open={moreOpen} onClose={() => setMoreOpen(false)} serverId={serverId} name={name} orq={orq}
                 provider={provider} semTerminal={semTerminal} temPergunta={!!askPayload} watchOnly={ofBench}
                 onAddDescription={descriptionEditable && !ownDescription ? openDescription : undefined}
                 recarregar={recarregavel ? { bloqueado: recarregarBloqueado, onPress: recarregar } : undefined}
                 trocarModo={modoTrocavel && !soLeitura && !codexPreThread ? { bloqueado: modoBloqueado, trocando: trocandoModo, onPress: trocarModo } : undefined} />
      {descriptionOpen !== null ? (
        <DescriptionSheet open={descriptionOpen} current={ownDescription} busy={descriptionBusy}
                          onSave={saveDescription} onClose={() => setDescriptionOpen(false)} />
      ) : null}
      <SessionPickerSheet open={pickerOpen} onClose={() => setPickerOpen(false)} atual={name} serverId={serverId} />
      {/* Faixas, lista e Composer no mesmo KAV: a lista termina acima do composer e as faixas não deslocam a origem dele. */}
      <KeyboardAvoidingView behavior="padding" automaticOffset style={styles.body}>
        <ComposerViewport above={<>
          <RenameSuggestion serverId={serverId} name={name} userMessages={userMessages} />
          <HandoffBand serverId={serverId} name={name} />
        </>}>
        {stateEvent?.codex_buffering ? (
          <Text style={styles.notice} accessibilityLiveRegion="polite">{m.chat_codex_buffering()}</Text>
        ) : null}
        {handoffError?.route === rota || firstInput && firstInput.phase !== 'sent' && firstIssue ? (
          <Text style={styles.aviso} accessibilityRole="alert">
            {handoffError?.route === rota ? handoffError.text : firstIssue?.message}
          </Text>
        ) : firstInput?.phase === 'send_unknown' ? (
          <Text style={styles.aviso} accessibilityRole="alert">{m.nova_conversa_envio_incerto()}</Text>
        ) : null}
        {!servidorSumiu && showsSessionProblem(problem, queuePanelShown) ? (
          <View style={styles.problem}><SessionProblem problem={problem} detail={problemDetail} /></View>
        ) : null}
        <View testID="chat-viewport" style={[styles.inner, { marginBottom: -Math.max(0, overlayH - BORDA_DOCK) }]}>
          {servidorSumiu ? (
            <View style={styles.erro}>
              <Text style={styles.hint}>{m.chat_servidor_removido()}</Text>
              <Text
                style={styles.retry}
                onPress={() => {
                  if (router.canGoBack()) router.back();
                  else router.replace('/');
                }}
                accessibilityRole="button"
              >
                {m.comum_voltar()}
              </Text>
            </View>
          ) : fetchedSession === null ? (
            <View style={styles.erro}>
              <Text style={styles.hint}>{m.chat_sessao_encerrada()}</Text>
              <Text style={styles.retry} onPress={() => router.replace('/')} accessibilityRole="button">
                {m.chat_voltar_sessoes()}
              </Text>
            </View>
          ) : codexPreThread ? (
            <View style={styles.erro}>
              <Text style={styles.hint}>{m.chat_sem_thread_codex()}</Text>
              {currentSession.startup_steps?.length ? (
                <ScrollView style={styles.steps} accessibilityLiveRegion="polite">
                  {currentSession.startup_steps.map((step, index, steps) => (
                    <Text key={index} style={[styles.step,
                      index === steps.length - 1 && currentSession.state === 'working' && styles.currentStep]}>
                      {index + 1}. {step}
                    </Text>
                  ))}
                </ScrollView>
              ) : (
              <Text style={styles.hint} accessibilityLiveRegion="polite">
                {currentSession.label || currentSession.question || m.chat_sem_thread_codex_hint()}
              </Text>
              )}
              <Text style={styles.retry} accessibilityRole="button"
                onPress={() => router.push(`/s/${serverId}/${name}/terminal` as never)}>
                {m.chat_abrir_terminal_codex()}
              </Text>
            </View>
          ) : loading && !error && !opening ? (
            <View style={styles.carregando}>
              <ActivityIndicator />
              <Text style={styles.hint}>{m.chat_carregando_historico()}</Text>
            </View>
          ) : error ? (
            <View style={styles.erro}>
              <Text style={styles.hint}>{error}</Text>
              <Text style={styles.retry} onPress={chat.retry} accessibilityRole="button">
                {m.lista_tentar_novamente()}
              </Text>
            </View>
          ) : (
            <LiveMessageList
              maxReading={maxReading}
              chat={chat}
              events={opening?.events ?? events}
              // Sem revisão, outra leitura do fim refaz a lista em vez de contar como continuação.
              eventsRevision={opening ? undefined : eventsRevision}
              session={currentSession}
              olderFailed={olderFailed}
              olderLoading={olderLoading || !!opening}
              onLoadOlder={chat.loadOlder}
              pending={opening?.pending ?? pending}
              optionsSlot={optionsSlot}
              floating={!servidorSumiu && !ofBench && !askOpen && askPayload && askPending(askPayload, stateEvent)
                ? <AskReopenPill total={askPayload.questions?.length ?? 0} step={readAskDraft(askDraftScope(serverId, name), askPayload)?.step ?? 0}
                    onPress={chat.reopenAsk} /> : undefined}
              sessionName={name}
              serverId={serverId}
              bottomInset={overlayH}
              stateEvent={stateEvent}
              turnSeen={turnSeen}
              agentesRodando={opening?.agentesRodando ?? agentesRodando}
              agentRuns={opening?.agentRuns ?? agentRuns}
              agentSubagents={agentData}
              onOpenAgent={onOpenAgent}
              subagents={subagents}
              queuePanel={opening?.queuePanel ?? queuePanel}
              canQuote={!opening && !servidorSumiu && fetchedSession !== null && !dead && !orq && !soLeitura}
            />
          )}
        </View>
        <VoiceOrbSlot />
        <ComposerDock onLayout={({ nativeEvent: { layout } }) => {
          setDockH(layout.height);
          // No tablet os painéis podem deixar a conversa mais estreita que a tela do celular.
          setRoomyComposer(layout.width >= 360);
        }} hasBox={canWrite} notices={<>
        {!servidorSumiu && !dead && stateEvent?.codex_commands?.length
          ? <CodexCommandsChip commands={stateEvent.codex_commands} onPress={onAbrirAgentes} /> : null}
        {sseRecusado && !servidorSumiu && !codexPreThread ? (
          <View style={styles.sseRecusado} accessibilityRole="alert">
            <Text style={styles.sseRecusadoTexto}>{m.chat_sse_recusado()}</Text>
            <Text style={styles.retry} onPress={chat.retry} accessibilityRole="button">
              {m.chat_sse_tentar()}
            </Text>
          </View>
        ) : null}
        {!servidorSumiu ? <TuiPill serverId={serverId} name={name} overlay={!!stateEvent?.overlay} login={!!stateEvent?.login} /> : null}
        {!servidorSumiu && recarregavel && semTerminal ? <RecarregarPill motivo={stateEvent?.recarregar_motivo} bloqueado={recarregarBloqueado} onPress={recarregar} /> : null}
        {!servidorSumiu ? <SessionVaultRequests serverId={serverId} name={name} /> : null}
        {!servidorSumiu ? <SessionIntegrationRequests serverId={serverId} name={name} /> : null}
        {!servidorSumiu ? <SessionOutboxRequests serverId={serverId} name={name} /> : null}
        {canWrite ? <PairAccessRequestBanner serverId={serverId} name={name} /> : null}
        </>}>
        <View testID="mods-dock" style={styles.modsDock} onLayout={(e) => setModsH(e.nativeEvent.layout.height)}>
          {modsCanMount
            ? <PluginUi key={rota} serverId={serverId} name={name} readOnly={soLeitura} /> : null}
        </View>
        {!servidorSumiu && !codexPreThread && fetchedSession !== null
          ? dead
            ? (
              <View style={styles.deadFooter}>
                <Text style={styles.deadText}>{m.chat_sessao_encerrada()}</Text>
                <Text
                  style={styles.retry}
                  onPress={() => {
                    if (router.canGoBack()) router.back();
                    else router.replace('/');
                  }}
                  accessibilityRole="button"
                >
                  {m.comum_voltar()}
                </Text>
              </View>
            )
            : orq
            ? <OrqFooter serverId={serverId} name={name} arbiter={listSession ? listSession.orq_arbiter : currentSession?.orq_arbiter} />
            : ofBench
            ? <Text style={styles.notice} accessibilityRole="text">{m.bench_mobile_chat_read_only()}</Text>
            : soLeitura
            ? <PairGuestCard serverId={serverId} name={name}
                fallback={<Text style={styles.notice} accessibilityRole="text">{m.native_par_so_leitura()}</Text>} />
            : (
              <MemoComposer key={rota} serverId={serverId} name={name} roomy={roomyComposer} draft={draft?.route === rota ? draft.text : undefined}
                        returned={returned?.route === rota ? returned.value : undefined}
                        onReturnedAdopted={onReturnedAdopted}
                        settingsRequest={settingsRequest?.route === rota ? settingsRequest : null}
                        onSettingsRequestConsumed={consumeSettingsRequest}
                        firstInputId={firstInput?.id} firstInputSent={firstInput?.phase === 'sent'} sessionProvider={provider}
                        headless={headless} onStop={handleStop} stopping={stopping} queuePanel={queuePanel} />
            )
          : null}
        </ComposerDock>
        <SendFlightLayer route={flightRoute(serverId, name)} />
        </ComposerViewport>
        {/* Linha de status do app de PC, colada embaixo da caixa e fora da área que a conversa cobre. */}
        {canWrite
          ? <ComposerStatusLine key={`status:${rota}`} serverId={serverId} name={name} onOpenSettings={openSettings} onOpenRepo={owner ? openRepo : undefined} />
          : null}
      </KeyboardAvoidingView>
    </>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: {
    flex: 1,
    minHeight: 0,
  },
  // Na doca apertada pelo teclado, a faixa dos mods cede altura junto com o composer: sem isso o campo saía do recorte.
  modsDock: { flexShrink: 1 },
  carregando: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[2] },
  inner: {
    flex: 1,
    overflow: 'hidden',
  },
  hint: {
    fontSize: theme.base.text.sm,
    color: theme.tokens.text.muted,
    textAlign: 'center',
    padding: theme.base.space[6],
  },
  erro: {
    flex: 1,
    justifyContent: 'center',
    gap: theme.base.space[2],
  },
  steps: {
    maxHeight: 320,
    marginHorizontal: theme.base.space[6],
  },
  step: {
    fontSize: theme.base.text.sm,
    color: theme.tokens.text.muted,
    marginBottom: theme.base.space[2],
  },
  currentStep: {
    color: theme.tokens.text.primary,
    fontWeight: theme.base.weight.semibold,
  },
  // Faixa, não tela cheia: a conversa já carregada continua legível — o que parou foi só a
  // atualização ao vivo.
  sseRecusado: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'center',
    gap: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    paddingHorizontal: theme.base.space[4],
    backgroundColor: theme.tokens.bg.base,
  },
  sseRecusadoTexto: {
    flexShrink: 1,
    fontSize: theme.base.text.sm,
    color: theme.tokens.text.muted,
  },
  // Ação de recuperação tem cara de botão: texto azul solto passava por link.
  retry: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    color: theme.tokens.accent.base,
    textAlign: 'center',
    alignSelf: 'center',
    minHeight: 40,
    lineHeight: 38,
    paddingHorizontal: theme.base.space[4],
    marginVertical: theme.base.space[1],
    borderWidth: 1,
    borderColor: theme.tokens.accent.base,
    borderRadius: theme.base.radius.full,
    overflow: 'hidden',
  },
  problem: {
    paddingHorizontal: theme.base.space[3],
    paddingTop: theme.base.space[2],
  },
  slot: {
    gap: theme.base.space[2],
  },
  aviso: {
    fontSize: theme.base.text.sm,
    color: theme.tokens.status.error,
    textAlign: 'center',
    paddingVertical: theme.base.space[1],
  },
  deadFooter: {
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
  },
  deadText: {
    fontSize: theme.base.text.sm,
    color: theme.tokens.text.muted,
    textAlign: 'center',
  },
  notice: {
    fontSize: theme.base.text.sm,
    color: theme.tokens.text.secondary,
    paddingVertical: theme.base.space[2],
    paddingHorizontal: theme.base.space[4],
  },
}));
