<script lang="ts">
  import { onMount, onDestroy, tick, untrack } from 'svelte';
  import { ctxPanel, reclamparLargura } from '../lib/ctxPanel.svelte';
  import NavBar from '../components/NavBar.svelte';
  import Spinner from '../components/Spinner.svelte';
  import MessageList from '../components/MessageList.svelte';
  import Composer from '../components/Composer.svelte';
  import PluginBand, { type PluginNotice } from '../components/PluginBand.svelte';
  import PluginPane from '../components/PluginPane.svelte';
  import PluginHide from '../components/PluginHide.svelte';
  import PluginToasts from '../components/PluginToasts.svelte';
  import LinkedChildrenBand from '../components/LinkedChildrenBand.svelte';
  import { copyText } from '../lib/clipboard';
  import { openInNewTab } from '../lib/openTab';
  import { desktop as janela } from '../lib/desktop.svelte';
  import CiteSelectionPill from '../components/CiteSelectionPill.svelte';
  import CiteReplyDialog from '../components/CiteReplyDialog.svelte';
  import { citeDialog } from '../lib/citeDialog.svelte';
  import { contextRefsKey } from '../lib/contextRefsDraft.svelte';
  import { citedRefs, composeWithContextRefs, pendingEchoDelivered, splitContextRefs, parseCodexOutput, userMessages, type ContextRef } from '@hangar/core';
  import { codexSubagentActivityKey, codexSubagentState, projectCodexSubagent } from '@hangar/core';
  import { itemModsCelular, modsCelular, modsNaTela } from '../lib/modsCelular.svelte';
  import { activePaneId, applyPluginUiDelta, closePluginPane, fieldSender, followLocalTab, inputPluginField, isMissingRoute, parsePluginToast, pluginFailureText, parsePluginUi, pressPluginButton, safeHref, showPluginPane, tabFollowsServer, type PluginControl, type PluginInputKind, type PluginSource, type PluginNode as PluginTree, type PluginPane as PluginPaneData, type PluginToast } from '@hangar/core';
  import SessionSwitcherSheet from '../components/SessionSwitcherSheet.svelte';
  import CreateSessionSheet from '../components/CreateSessionSheet.svelte';
  import UsageSheet from '../components/UsageSheet.svelte';
  import AccountsSheet from '../components/AccountsSheet.svelte';
  import Git from '../components/Git.svelte';
  import PreviewSheet from '../components/PreviewSheet.svelte';
  import ActivitySheet from '../components/ActivitySheet.svelte';
  import TerminalMirror from '../components/TerminalMirror.svelte';
  import TerminalMobile from '../components/TerminalMobile.svelte';
  import AskQuestionCard from '../components/AskQuestionCard.svelte';
  import AskQuestionSheet from '../components/AskQuestionSheet.svelte';
  import { isAgentSpeech, proposedPlan, recordsPreview } from '@hangar/core';
  import { implementCodexPlan as requestCodexPlanImplementation } from '@hangar/core';
  import RunSheet from '../components/RunSheet.svelte';
  import MoreSheet from '../components/MoreSheet.svelte';
import ShareSessionSheet from '../components/ShareSessionSheet.svelte';
  import ConfirmSheet from '../components/ConfirmSheet.svelte';
  import AttachmentsSheet from '../components/AttachmentsSheet.svelte';
  import CodexLimitsSheet from '../components/CodexLimitsSheet.svelte';
  import ForwardSheet from '../components/ForwardSheet.svelte';
  import BtwSheet from '../components/BtwSheet.svelte';
  import PairSheet from '../components/PairSheet.svelte';
  import OrquestracaoSheet from '../components/OrquestracaoSheet.svelte';
  import OrqPanelSheet from '../components/OrqPanelSheet.svelte';
  import { prefetchOrq, lerCaudaChat, guardarCaudaChat } from '../lib/queries';
  import { sessionsStore } from '../lib/sessionsStore.svelte';
  import { fitKeyboard } from '../lib/keyboardInset';
  import { listOnlyProblem, textoProblema } from '../lib/problema';
  import { aoAquecer, segurarAquecimento, soltarAquecimento } from '../lib/aquecimento';
  import { capacidades } from '../lib/capacidades.svelte';
  // Ciclo de import de propósito (PairChatModal importa este Chat): é o mesmo Chat montado por
  // dentro. Só o render é recursivo — o modal só existe com `peerChat` preenchido, e ele nunca
  // abre outro modal (o PairSheet de lá abre o dele, mas o `peerChat` é por instância).
  import PairChatModal from '../components/PairChatModal.svelte';
  import LoopSheet from '../components/LoopSheet.svelte';
  import RenameSuggestionStrip from '../components/RenameSuggestionStrip.svelte';
  import { requestRenameSuggestionOnce, type RenameSuggestionResult } from '@hangar/core';
  import DesktopSessionContext from '../components/DesktopSessionContext.svelte';
  import FileViewer from '../components/files/FileViewer.svelte';
  import { filesStores } from '../lib/filesStore.svelte';
  import { caminhosCitadosPorNome, resolverCitados } from '@hangar/core';
  import type { GitTabId } from '../lib/gitTabs';
  import { navegadorPanel, marcarNavAberto, atualizarNavUrl } from '../lib/navegadorPanel.svelte';
  import { loopBadge, LOOP_TONE_COLOR } from '@hangar/core';
  import {
    getHistory,
    getHistoryDesde,
    sendInput,
    setPermissionMode,
    setModoExecucao,
    recarregarSessao,
    setSessionAccount, setSessionEngineAccount, archiveRefFromJsonl, resumeArchivedConversation, getEngines, getEnginesForServer, type AccountTarget, type CliProxyAccount,
    steerSession,
    broadcast,
    selectOption,
    submitSelected,
    interrupt,
    openEventStream, type EventSourceLike,
    getSessions,
    createSession,
    getWorkflows,
    getSubagents,
    answerQuestions,
    skipQuestion,
    getRunners,
    isAbortError,
    isTimeoutError,
    getPlan,
    getSessionPlanPreview,
    getConfig, getConfigForServer,
    descartarDaFila,
  } from '@hangar/core';
  import { dictations, draftStorageKey, parseStoredDraft, readMigrating } from '../lib/dictationStore.svelte';
  import { formataErro, groupShowTargets, showSession, type AggSession } from '@hangar/core';
  import QueuePanel from '../components/QueuePanel.svelte';
  import {
    beginQueueEdit, cancelQueuedMessage, currentQueuePanel, echoInQueuePanel, editQueuedMessage, hiddenByQueuePanel, parseQueuePanel,
    queueEditExitText, queueEditLeft, queueEditPayload, queueRemovedBubbleIds, reorderQueuedMessage, steerQueuedMessage,
    type QueueEdit, type QueuePanel as QueuePanelModel,
  } from '@hangar/core';
  import { fmtDur } from '../lib/fmt';
  import { hasSeam, mergeHistoryWithLiveRetiring } from '@hangar/core';
  import { especificidade, donoDaLinha } from '@hangar/core';
  import { DELIVERY_STALLED, parseStatusLine, queuedMessages } from '@hangar/core';
  import { closeHangarTerminal, closeShortcutTerminal, mergeProjectShortcuts, runShortcutShell, runCodeCommand, sendsDirect, shortcutMissingSecret } from '@hangar/core';
  import { runsInHangar, answersInApp, hangarHome, hangarKeyOf, OutdatedServerError } from '@hangar/core';
  import {
    hangarForShortcut, hangarOf, liveTerminals, openQuestion, requestHangarTab, sessionTerminalFor, takeHangarTab,
  } from '../lib/hangarTerminals.svelte';
  import { shortcutTerminals, shortcutTerminalsOf, refreshShortcutTerminals, focusShortcutTerminal } from '../lib/shortcutTerminals.svelte';
  import type { ShortcutSendText, ShortcutShell } from '@hangar/core';
  import {
    shortcutsFor, loadShortcuts, projectShortcutsFor, projectShortcutsError, loadProjectShortcuts, customOf,
  } from '../lib/shortcuts.svelte';
  import { abrirConfig } from '../lib/configNav';
  import { viewingToggle } from '@hangar/core';
  import { watchAttention } from '../lib/viewing';
  import { listServers, listOwnServers, getActiveId, getBaseUrl, selectServer, isActiveInvite } from '../lib/auth';
  import { parentSessionServerId, provideSessionServer } from '../lib/sessionServer';
  import { getIdentificador } from '../lib/peers';
  import { destinoDoRemetente } from '../lib/remetente';
  import { agentIdentities, createActivityFolder, hasAgentIdentity, matchAgentSubagent, projectSubagentActivity, subagentEnded } from '@hangar/core';
  import type { ChatEvent, StateEvent, StatsEvent, State, SessionInfo, AskQuestionPayload, AnswerItem, Provider, PlanDetail, UploadFile, SessionOpeningExtras, SubagentRun } from '@hangar/core';
  import type { WorkspaceAction } from '../lib/workspaceCommands';
  import { workspaceSessionKey } from '../lib/workspaceCommands';
  import { countAwaiting, nextAwaiting, providerName, untrackedReason, stateColors, isOrq } from '@hangar/core';
  import { chipDaConta } from '../lib/conta';
  import { quotaFeed } from '../lib/quotaFeed.svelte';
  import { faixaDeCota, piorJanela } from '../lib/cota';
  import * as diag from '../lib/diag';
  import { ttsPlayer } from '../lib/ttsPlayer.svelte';
  import * as m from '../paraglide/messages';
  import { liveVoiceStore } from '../lib/liveVoiceStore.svelte';
  import { ouvirTexto } from '../lib/ouvir';
  import { textoFalavelComCodigo } from '../lib/speakable';
  import { segredos } from '../lib/segredos.svelte';

  type ClaudePlanDiscovery = {
    name: string;
    path: string;
    markdown?: string;
    anchor_id?: string | null;
  };

  interface Props {
    sessionName: string;
    onBack: () => void;
    onNavigateToChat: (name: string) => void;
    desktop?: boolean;   // montado no DesktopShell -> header sem "voltar"/switcher + atalhos de teclado
    onOpenSplit?: (name: string) => void; // desktop: abre o chat do PAR lado a lado (split view)
    // Painel de terminal real (xterm.js) na faixa do DesktopShell. So o DesktopShell sabe montar o
    // painel (e qual dos 3 <Chat> pediu); no celular fica undefined e abrirTerminalReal cai no espelho.
    onOpenTerminalPanel?: (headless?: boolean) => void;
    // True quando ESTA sessao ja tem o painel de terminal REAL aberto (o DesktopShell so sabe qual
    // dos 3 <Chat> e o dono). abrirTerminalReal, no desktop, nao mexe em mirrorOpen -- sem isto a
    // pilula "toque pra abrir" e o pulso do botao continuavam ativos com o painel ja aberto embaixo.
    terminalPanelOpen?: boolean;
    // Capacidade do SERVIDOR (GET /api/config, `somente_leitura.terminal_panel`): `pty` e POSIX-only,
    // entao no Windows o painel nao existe. Default true (assume capaz) pra nao piscar pro espelho
    // enquanto o DesktopShell ainda esta buscando a config -- so vira false quando o servidor confirma
    // que nao da. O mobile nunca passa isto (o painel real ja e desktop-only por outro motivo).
    terminalPanelDisponivel?: boolean;
    // Chrome global do DesktopShell: reserva espaço acima da 1ª mensagem e delega Cmd/Ctrl+K à
    // paleta cross-server. O mobile não passa nenhum dos dois e mantém o comportamento anterior.
    topInset?: number;
    onOpenWorkspacePalette?: () => void;
    showContextPanel?: boolean;
    // Onde o painel de contexto vai DESENHAR: uma coluna do DesktopShell, irmã da conversa e da
    // coluna de git. O painel continua sendo filho deste componente (são 43 props vindas daqui);
    // só o nó muda de pai. Sem destino, ele fica escondido em vez de aparecer solto no meio do
    // chat — é o estado de um quadro só (o slot do shell entra no mesmo flush).
    ctxHost?: HTMLElement | null;
    // Follow-up visual: existe um toggle do painel de contexto FORA dele (barra de abas no modo
    // 'tabs', ou rodapé do rail no modo 'rail' com a sidebar recolhida) — repassado ao
    // DesktopSessionContext pra ele não duplicar o botão nem virar aba vertical.
    ctxToggleExterno?: boolean;
    publishWorkspaceActions?: boolean;
    onWorkspaceActionsChange?: (actions: WorkspaceAction[]) => void;
    // Este Chat já está DENTRO do modal do par. Corta a recursão: sem isso o par de lá é esta
    // mesma sessão, e abrir "o par num modal" empilhava modal sobre modal (3+ SSE abertos).
    nested?: boolean;
    // Split do desktop: o pane é estreito e a NavBar inteira vira ruído de mobile — no lugar dela
    // entra uma aba fina (bolinha de estado + nome + ✕). As ações da NavBar ficam acessíveis
    // fechando o split (o painel de contexto volta) — decisão de 2026-08-21.
    splitTab?: boolean;
    // ✕ da aba (só os panes de split têm; o principal não fecha sozinho).
    onCloseSplit?: () => void;
  }
  let {
    sessionName, onBack, onNavigateToChat, desktop = false, onOpenSplit, onOpenTerminalPanel,
    terminalPanelOpen = false, terminalPanelDisponivel = true,
    topInset = 0, onOpenWorkspacePalette, showContextPanel = false, ctxHost = null,
    ctxToggleExterno = false,
    publishWorkspaceActions = false, onWorkspaceActionsChange, nested = false,
    splitTab = false, onCloseSplit,
  }: Props = $props();

  // Sessão abrindo: os aquecimentos de cache (aqui e no Composer) esperam a conversa pintar antes
  // de tocar no backend. AQUI no corpo do script, e não num $effect: o corpo do pai roda antes de
  // o Composer existir, e um $effect rodaria DEPOIS dos efeitos dele — tarde demais pra segurar.
  // Solto no `finally` do loadHistory; ver lib/aquecimento pros números que motivaram isto.
  // O nome fica preso numa const: é a MESMA chave que o `finally` do loadHistory precisa usar pra
  // soltar. Um portão por sessão porque o app monta vários Chat ao mesmo tempo (split, chat do par).
  // svelte-ignore state_referenced_locally
  // Capturar o valor inicial é o certo AQUI, não um descuido: `sessionName` não muda dentro de uma
  // instância — TODO `<Chat>` do app vive dentro de um `{#key}` pela sessão (App.svelte:483,
  // DesktopShell.svelte:481/505, PairChatModal.svelte:23), justamente porque SSE e histórico ficam
  // amarrados a ela. E o `finally` do loadHistory PRECISA soltar exatamente a mesma chave.
  const sessaoDoPortao = sessionName;
  segurarAquecimento(sessaoDoPortao);
  const aquecimento = new AbortController();
  onDestroy(() => aquecimento.abort());

  let events = $state<ChatEvent[]>([]);
  const retiredQueuedIds = new Set<string>();
  // Costura com o histórico: a bolha da fila que a mensagem real aposentou fica aposentada também
  // para a reconexão do SSE, que reenvia a fila inteira.
  function mergeAposentando(history: ChatEvent[], opts: Parameters<typeof mergeHistoryWithLiveRetiring>[2]): ChatEvent[] {
    const r = mergeHistoryWithLiveRetiring(history, events, opts);
    for (const id of r.retired) retiredQueuedIds.add(id);
    return r.events;
  }
  // Sobe a cada CARGA de histórico (pintar do cache, chegar a cauda, trocar de transcript). A
  // MessageList re-ancora a janela na cauda a cada mudança — sem isso, uma carga que chega com a
  // lista já montada pode ficar fora da fatia visível e a conversa para na mensagem anterior.
  let ancora = $state(0);
  // Validador da cauda que está na tela (o `ETag` da última resposta do /history). Vai pro cache no
  // onDestroy e volta como pergunta na entrada seguinte.
  let etagCauda: string | null = null;
  // Dono da conversa, capturado na ENTRADA. O `onDestroy` não pode perguntar "qual o servidor
  // ativo?": navegando pra um chat de outra máquina, o `applyRouteServer` já trocou o ativo antes
  // de este Chat desmontar, e a cauda desta sessão seria gravada sob a chave da OUTRA máquina.
  // Mesmo padrão do `filesChave` abaixo, e pelo mesmo motivo.
  // Aninhado (sessão do par no modal), a máquina é a do chat de fora, não a do ativo do momento.
  const servidorDaCauda = (untrack(() => nested) ? parentSessionServerId() : undefined) ?? getActiveId() ?? '';
  // Servidor DESTA sessão, fixado na entrada pelo mesmo motivo: os terminais No Hangar e as perguntas
  // são consultados por servidor, e o ativo pode mudar sob um Chat aberto por overlay.
  const chatServerId = servidorDaCauda;
  const sessionServer = provideSessionServer(chatServerId);

  // Store da aba Arquivos — MESMA instância do FilesPanel (registry por identidade
  // serverId::sessionName). Quem desenha o arquivo aberto no DESKTOP é este Chat (mock 2: o
  // arquivo cobre a conversa, a árvore fica viva no painel); o FilesPanel só marca a seleção.
  // No celular quem monta o visor é o próprio FilesPanel (Task 12) — daí o `desktop` abaixo.
  // retain/release: mesmo padrão do FilesPanel, o App remonta este Chat por {#key} a cada troca
  // de sessão e um store do mount morreria com o estado.
  // svelte-ignore state_referenced_locally — captura intencional: o App remonta este Chat por
  // {#key} a cada troca de sessao, entao o store do mount e o store da sessao — se a prop
  // mudasse no meio (nao muda), o FilesStore novo substituiria o velho e a regua de pastas
  // abertas morreria. Mesmo padrao do FilesPanel. A chave e a MESMA identidade do shell
  // (serverId::nome) que o FilesPanel usa — nunca calculada diferente por caller.
  const filesChave = `${getActiveId() ?? ''}::${sessionName}`;
  // svelte-ignore state_referenced_locally — a linha acima ja tem o ignore no comentario de
  // bloco; esta referência a sessionName (retain/release) e a mesma captura intencional.
  const filesStore = filesStores.retain(filesChave, sessionName);
  onDestroy(() => filesStores.release(filesChave));

  // Breakpoint do visor de arquivo e do painel de contexto: abaixo de 1280px os dois sao
  // display:none (CSS, mesma regua do DesktopSessionContext), entao um visor "aberto" nessa
  // largura seria conversa inerte com arquivo invisivel (B5, rodada 3). Mesmo padrao do isWide.
  let isDesktopLargo = $state(
    typeof window !== 'undefined' && window.matchMedia('(min-width: 1280px)').matches,
  );

  // Largura REAL da coluna de conversa: a tela do chat menos a faixa do painel de contexto (o
  // navegador embutido é o caso extremo — sobram ~500px numa janela de 1900). Abaixo de 820 a
  // coluna É uma tela de celular, e lista/composer usam o arranjo de celular. As media queries
  // desses componentes medem a JANELA e não veem isto, por isso a régua vem daqui, por classe e
  // por prop, em vez de container query: `container-type` no .chat-screen viraria containing
  // block pros sheets position:fixed que moram dentro dele.
  // Desde que o painel virou COLUNA do shell, não há mais o que descontar: ele não fica por cima
  // da conversa, então o `clientWidth` daqui já é a largura livre. A subtração que existia aqui
  // (a faixa do painel) passaria a tirar duas vezes — a conversa se daria por estreita 264px
  // antes da hora e cairia no arranjo de celular numa janela larga.
  let larguraTela = $state(0);
  const larguraColuna = $derived(larguraTela);
  const colunaEstreita = $derived(desktop && larguraColuna > 0 && larguraColuna < 820);

  // O painel de contexto esta VISIVEL? (B1, Task 12): o Git desktop so esconde a aba Arquivos
  // quando este host existe — a MESMA condicao do visorAberto (incluindo a faixa de 1280px em
  // que o painel e display:none). Derivada aqui e passada ao Git, nunca recalculada no modal.
  const filesInContext = $derived(desktop && isDesktopLargo && showContextPanel && !ctxPanel.recolhido);
  // Painel de contexto REALMENTE na tela: quem tem um aviso pra dar escolhe entre ele e a pill.
  const painelCtxAberto = $derived(desktop && showContextPanel && !ctxPanel.recolhido);

  // O visor segue o painel de contexto: some quando o painel fecha ou recolhe — e abaixo de
  // 1280px, largura em que os dois sao display:none — e o estado fica no store; reabrir o
  // painel restaura o arquivo (mesma regua de "pasta aberta continua aberta").
  const visorAberto = $derived(filesInContext && filesStore.selecionado !== null);
  // Path do arquivo aberto — variável LOCAL de propósito: dentro do {#if visorAberto} o template
  // estreita o tipo pra string (filesStore.selecionado é string | null e o TS não acompanha o if).
  const arquivoAberto = $derived(filesStore.selecionado);

  // Foco do visor (B5): o arquivo cobre a conversa sem véu, então o Tab não pode alcançar os
  // controles escondidos (MessageList/composer) — o underlay fica `inert` — e o foco tem dono:
  // captura o treeitem/resultado que abriu, move pro Fechar do visor, e devolve ao fechar
  // (×, voltar ou Esc). Sem isto o foco morria no elemento destruído ao fechar.
  let abridorEl: HTMLElement | null = null;
  let visorFocou = false;
  $effect(() => {
    if (!visorAberto) return;
    // O clique que abriu ainda tem o foco (treeitem/resultado) — captura antes de mover.
    abridorEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // Move o foco pro Fechar DEPOIS do mount do FileViewer (mesmo flush, tick garante).
    visorFocou = false;
    void tick().then(() => {
      if (!visorAberto || visorFocou) return;   // fechou/trocou no meio do tick
      visorFocou = true;
      (screenEl?.querySelector<HTMLElement>('.arq-visor button'))?.focus();
    });
  });

  // Única saída do visor (×, voltar e Esc passam por aqui): limpa a seleção e devolve o foco
  // ao elemento que abriu — depois do tick, quando o visor já desmontou. O alvo so recebe o
  // foco se AINDA estiver conectado e visivel: no resize para <1280px o abridor (treeitem do
  // painel) esta display:none junto com o painel, e focar elemento oculto devolve o foco pro
  // body em vez de "devolver" (B5, rodada 4). O visor fechou: a marca de ownership morre (B1,
  // rodada 5) — uma transicao de resize posterior nao pode limpar nada em nome deste visor.
  function fecharVisor() {
    chatVisorEsteveAberto = false;
    const alvo = abridorEl;
    filesStore.selecionado = null;
    abridorEl = null;
    void tick().then(() => {
      if (alvo?.isConnected && alvo.getClientRects().length > 0) alvo.focus();
    });
  }

  // Resize para desktop estreito (B5, Task 11): abaixo de 1280px o visor e o painel sao
  // display:none e o visorAberto desliga — sem limpar a selecao, a conversa inteira ficaria
  // inerte com o arquivo invisivel. Limpa a selecao (voltar a largo monta o visor so com nova
  // selecao) e devolve o foco a um controle vivo do Chat: o Fechar do visor acabou de ser
  // escondido junto, e o abridor (treeitem do painel, display:none) tambem.
  // O guard de OWNERSHIP (B1/B2, Task 12): este Chat e o GitTabs do desktop sem contexto
  // compartilham o MESMO FilesStore. A limpeza so vale quando o visor era DO CHAT — a marca
  // chatVisorEsteveAberto e capturada no listener do matchMedia (transicao real, antes do
  // flush). Montagem ja estreita ou visor do Git: a marca fica false, nada e limpo e o foco
  // nao sai do modal.
  // O foco so pode ir DEPOIS do flush: o inert do underlay sai junto com a limpeza da selecao
  // acima, e focar sob inert e no-op (bloqueado no navegador e no happy-dom). Sessao morta nao
  // tem Composer (o bottom-dock vira o .dead-footer com o botao voltar) — o alvo cai no botao
  // que o usuario VE (B5, rodada 4).
  let chatVisorEsteveAberto = $state(false);
  $effect(() => {
    if (!desktop || isDesktopLargo) return;
    if (!chatVisorEsteveAberto) return;   // o visor nao era do Chat (Git, ou montagem estreita)
    chatVisorEsteveAberto = false;        // consome a transicao: limpa UMA vez, nao toda selecao
    if (filesStore.selecionado === null) return;
    fecharVisor();
    void tick().then(() => {
      // Modal aberto por cima (o Git do desktop e um BottomSheet role=dialog): o foco e DELE —
      // mover para o Composer atras do veu deixaria o usuario digitando invisivel (mesmo guard
      // do Composer.svelte e do DesktopShell, com o :not(.board-overlay) junto). A limpeza da
      // selecao acima ja aconteceu; so o foco nao viaja. O role=dialog so existe no DOM com a
      // folha aberta, por isso a leitura e aqui, apos o flush.
      if (document.querySelector('[role="dialog"]:not(.board-overlay)')) return;
      if (composerRef) composerRef.focus();
      else screenEl?.querySelector<HTMLElement>('.dead-footer .back-btn')?.focus();
    });
  });
  // O visor do Chat desmontou sem transicao (fechou, ou o contexto recolheu): a marca morre —
  // declarado DEPOIS do effect de transicao para nao competir com ele no mesmo flush.
  $effect(() => {
    if (!visorAberto) chatVisorEsteveAberto = false;
  });

  // Cache de prompt: o ULTIMO turno do assistente manda. Usar a cache renova o prazo, entao a
  // conta corre da hora do turno mais recente, e o TTL vem MEDIDO do transcript (1h ou 5min) —
  // sem os dois campos o Composer nao mostra prazo nenhum, em vez de inventar um.
  const lastCache = $derived.by(() => {
    // Duas buscas distintas de proposito. A ANCORA e o ultimo turno que tocou a cache (leu ou
    // gravou), porque usar renova o prazo. O TTL so aparece no turno que GRAVA — um turno que
    // apenas le vem sem ele. Exigir os dois no mesmo evento ancorava a conta num turno de escrita
    // antigo e subestimava o tempo restante (ate mostrar "expirou" com a cache recem-renovada).
    let ts: number | null = null;
    let read = 0;
    let ttl: number | null = null;
    for (let i = events.length - 1; i >= 0; i--) {
      const e = events[i];
      if (e.kind !== 'assistant_msg') continue;
      if (ts === null && e.ts && ((e.cache_read ?? 0) > 0 || e.cache_ttl_s)) {
        ts = e.ts;
        read = e.cache_read ?? 0;
      }
      if (ttl === null && e.cache_ttl_s) ttl = e.cache_ttl_s;
      if (ts !== null && ttl !== null) break;
    }
    return ts !== null && ttl !== null ? { ts, ttl, read } : null;
  });
  // Índice id->posição em `events`. O SSE re-emite o transcript INTEIRO a cada (re)conexão; sem isto
  // o dedup fazia findIndex O(n) por evento = O(n²) por reconexão -> em conversa longa (n grande), no
  // celular (reconecta a cada background/foreground), congelava a main thread. Map = lookup O(1).
  const idIndex = new Map<string, number>();
  // Índice onde um evento com este relógio entra: antes do primeiro evento (do fim pro início)
  // com `ts` maior. `tool_result` e afins não têm `ts` e seguem o evento anterior — por isso não
  // decidem nada e não param a varredura; um `?? 0` neles mandava tudo pro fim.
  function posicaoPeloRelogio(quando: number): number {
    let pos = events.length;
    for (let k = events.length - 1; k >= 0; k--) {
      const t = events[k].ts;
      if (typeof t !== 'number') continue;
      if (t > quando + 1) pos = k;
      else break;
    }
    return pos;
  }

  function rebuildIndex() {
    idIndex.clear();
    for (let i = 0; i < events.length; i++) idIndex.set(events[i].id, i);
  }
  // Ids de assistant_msg que SUBSTITUIRAM um preview visivel: entram sem animacao (o texto ja
  // estava na tela via preview — re-animar era o "pisca" que fazia perder a posicao de leitura).
  const swapIds = new Set<string>();
  let stateEvent = $state<StateEvent | null>(null);
  // Faixa de estatísticas (evento SSE `stats`). Só o último snapshot importa (full-replace).
  let statsEvent = $state<StatsEvent | null>(null);
  let loading = $state(true);
  let error = $state('');
  let es: EventSourceLike | null = null;
  let watchdog: ReturnType<typeof setTimeout> | undefined;     // liveness: reconecta se a conexao morrer calada
  let reabertoPeloWatchdogEm = 0;
  // Última posição recebida do transcript; reenviada no reconnect pra retomar exatamente dali.
  let lastEventId: string | null = null;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  // Conexão aberta sem o evento `queue` no retrato (a sessão voltou ao Python): a lista antiga do servidor sai.
  let queueAbsentTimer: ReturnType<typeof setTimeout> | undefined;
  let screenEl: HTMLElement | undefined = $state();
  let pending = $state<{ id: string; text: string; solid?: boolean; afterId?: string }[]>([]);
  // Draft do composer (bindable): o interrupt devolve a msg pendente aqui pra editar e reenviar.
  // PERSISTIDO por sessao no localStorage: o iOS mata/recarrega o PWA em background e o texto
  // digitado evaporava (ir buscar algo noutro app = perder o rascunho); trocar de sessao remonta
  // o Chat e zerava tambem. Restaura no mount; enviar limpa o campo -> remove a chave junto.
  // Snapshot do mount de proposito: o App remonta o Chat por {#key sessionName} a cada troca.
  // Com o servidor na chave: a sessão "hangar" de duas máquinas não divide rascunho. A chave
  // antiga (só o nome) é lida uma vez e movida.
  // svelte-ignore state_referenced_locally
  const draftKey = draftStorageKey(chatServerId, sessionName);
  // O rascunho guarda o TRANSCRIPT de quem o escreveu: nome se repete. Uma sessão morta e recriada
  // com o mesmo nome (a época de recriação só vive com o app aberto) abria com o texto da anterior.
  function lerRascunho(): { text: string; jsonl: string | null } {
    return parseStoredDraft(readMigrating(draftKey, `cp-draft:${sessionName}`));
  }
  const rascunhoSalvo = lerRascunho();
  // Com transcript gravado, só restaura depois de conferir que é o desta sessão.
  let rascunhoConferido = $state(rascunhoSalvo.jsonl === null);
  let composerText = $state(rascunhoSalvo.jsonl === null ? rascunhoSalvo.text : '');
  // Painel "Na fila": a lista do servidor (evento `queue`) ou, sem ele, a derivada das bolhas.
  let serverQueue = $state<QueuePanelModel | null>(null);
  let queueEdit = $state<QueueEdit | null>(null);
  let queueBusy = $state(false);
  // Só fora do desktop: a vista desktop do web fica como está (o desktop evolui no nativo).
  const queuePanelShown = $derived(!desktop);
  const queueList = $derived(currentQueuePanel(serverQueue, events));
  // O eco local que já está no painel some da conversa: senão a mesma mensagem aparece duas vezes.
  const pendingShown = $derived(queuePanelShown ? pending.filter((p) => !echoInQueuePanel(p.text, queueList)) : pending);
  // A entrada em edição saiu da fila (entregue, orientada ou apagada noutro aparelho): avisa e devolve o campo.
  $effect(() => {
    if (!queueEdit) return;
    const left = queueEditLeft(queueEdit, queueList, untrack(() => composerText));
    if (!left) return;
    leaveQueueEdit(left.composerText);
    mostrarAviso(m.queue_entry_gone());
  });
  $effect(() => {
    if (rascunhoConferido || !sessionJsonl) return;
    rascunhoConferido = true;
    if (sessionJsonl === rascunhoSalvo.jsonl) { if (!composerText) composerText = rascunhoSalvo.text; }
    else try { localStorage.removeItem(draftKey); } catch { /* sem storage */ }
  });
  $effect(() => {
    const texto = composerText;
    const jsonl = sessionJsonl;
    if (!rascunhoConferido) return;      // antes de conferir, apagar aqui perderia o rascunho certo
    // Em edição o campo tem o texto da fila, não o rascunho: o guardado continua o de antes da edição.
    if (queueEdit) return;
    try {
      if (texto) localStorage.setItem(draftKey, JSON.stringify({ text: texto, jsonl }));
      else localStorage.removeItem(draftKey);
    } catch { /* sem storage: o rascunho vive só na memória */ }
  });
  // Preview AO VIVO do bloco de assistente em voo (lido do pane via SSE 'preview'). Texto-completo,
  // full-replace; some quando o assistant_msg canonico (do .jsonl) cobre o texto — sair de working
  // so agenda o drop (carencia abaixo), nunca apaga na hora.
  let previewText = $state('');
  // Texto da previa e markdown CRU (veio do agente: sidecar do Pi, deltas do Codex) e nao texto ja
  // pintado pela TUI. Decide se a bolha RENDERIZA -- ver AssistantBubble.
  let previewMd = $state(false);
  // Previa INCREMENTAL (so cresce no fim): sidecar/deltas, ou a costura do pane do Kimi
  // (_costurar no backend). Libera a bolha sem o teto de 10 linhas do texto raspado.
  let previewFull = $state(false);
  // Prévia dos deltas do próprio modelo (sem terminal, Codex): já chega no ritmo real, sem digitação.
  let previewVivo = $state(false);
  // Carencia entre o fim do turno e a bolha real: o Stop (hook) chega ANTES do tail do .jsonl
  // entregar o assistant_msg, entao apagar a previa na hora abria um buraco de ~1-2s no meio da
  // leitura e a bolha voltava re-animando. Sair de working AGENDA o drop; quem apaga de verdade
  // e o swap atomico do assistant_msg. O timer so vence se o bloco nunca vier (turno so de
  // ferramentas / interrompido) — a previa orfa nao pode ficar congelada pra sempre.
  let previewDropTimer: ReturnType<typeof setTimeout> | undefined;
  // Raciocínio em voo (SSE 'pensamento': Claude sem terminal e Codex). O "" do servidor chega antes do
  // bloco pelo tail do .jsonl: apagar na hora abriria um buraco. Quem apaga é o `thinking` real;
  // o timer só vence se ele nunca vier (interrupção).
  let pensamentoVivo = $state('');
  let commandOutput = $state<Record<string, string>>({});
  let sugestao = $state('');
  // Faixa acima do prompt que os mods do Claude Code desenham (SSE 'plugin_ui').
  let pluginBand = $state<PluginTree>(null);
  let pluginPanes = $state<PluginPaneData[]>([]);
  // Campos novos do `plugin_ui`. Ausentes num servidor antigo: aba pela escolha local, faixa com o teto em colunas
  // e `Input` desabilitado.
  let pluginShownId = $state<string | null | undefined>(undefined);
  let pluginColumns = $state<number | null>(null);
  let pluginSource = $state<PluginSource | null>(null);
  // Escolha local da aba: começa no último painel aberto e sobrevive aos redesenhos.
  let pluginLocalTab = $state<string | null>(null);
  // Dado cru da última vista, de onde parte o `plugin_ui_delta`. Fora do `$state`: árvore de centenas de KB.
  let pluginRaw: unknown = null;
  const pluginActivePane = $derived.by(() => {
    const id = activePaneId(pluginPanes.map((p) => p.id), pluginShownId, pluginLocalTab);
    return pluginPanes.find((p) => p.id === id) ?? null;
  });
  // Celular: a interface dos mods fica oculta até a pessoa ligar no "⋯" (preferência do aparelho). Os avisos
  // (toasts) seguem, e com ela oculta o app não chama nenhuma rota de mod.
  const modsVisiveis = $derived(modsNaTela(janela.atual, modsCelular.ligado));
  const modsItem = $derived(itemModsCelular(janela.atual, pluginBand, pluginPanes.length));
  // Avisos (`$.ui.toast`) dos mods (SSE 'plugin_toast'). A reconexão repõe os que ainda não
  // venceram: o id diz quais já passaram por aqui.
  let pluginToasts = $state<PluginToast[]>([]);
  const pluginToastsSeen = new Set<string>();
  const pluginToastTimers = new Map<string, ReturnType<typeof setTimeout>>();
  function dismissPluginToast(id: string) {
    clearTimeout(pluginToastTimers.get(id));
    pluginToastTimers.delete(id);
    pluginToasts = pluginToasts.filter((t) => t.id !== id);
  }
  function showPluginToast(t: PluginToast) {
    if (pluginToastsSeen.has(t.id)) return;
    pluginToastsSeen.add(t.id);
    // No máximo 4 na tela: um mod insistente não cobre a conversa.
    while (pluginToasts.length >= 4) dismissPluginToast(pluginToasts[0].id);
    pluginToasts = [...pluginToasts, t];
    pluginToastTimers.set(t.id, setTimeout(() => dismissPluginToast(t.id), t.timeoutMs));
  }
  // Aviso de prazo longo não segura a conversa fechada na memória até vencer.
  onDestroy(() => pluginToastTimers.forEach((timer) => clearTimeout(timer)));
  // Resultado do último clique num botão de mod; some sozinho.
  let pluginNotice = $state<PluginNotice | null>(null);
  let pluginNoticeTimer: ReturnType<typeof setTimeout> | undefined;
  function showPluginNotice(text: string, error: boolean, extra: { href?: string; action?: () => void } = {}) {
    clearTimeout(pluginNoticeTimer);
    pluginNotice = { text, error, ...extra };
    pluginNoticeTimer = setTimeout(() => (pluginNotice = null), extra.href || extra.action ? 10000 : 4000);
  }
  // O clique vira clique de mouse no terminal da sessão; o que o mod copiar ou mandar abrir acontece
  // aqui, no aparelho de quem clicou, e não na máquina do terminal.
  async function pressPlugin(site: string, button: PluginControl) {
    if (!modsVisiveis) return;
    try {
      const r = await pressPluginButton(sessionName, site, button, sessionServer());
      const texto = r.copied;
      if (texto) {
        // Depois do `await` o iOS já não conta o toque como gesto: o aviso vira um botão que copia
        // dentro do próximo toque.
        if (await copyText(texto)) showPluginNotice(m.plugin_copiado(), false);
        else showPluginNotice(m.plugin_toque_para_copiar(), false, {
          action: () => void copyText(texto).then((ok) => ok && showPluginNotice(m.plugin_copiado(), false)),
        });
      }
      const url = safeHref(r.opened);
      // Depois do `await` o navegador pode não contar mais como gesto da pessoa e bloquear a janela.
      if (url && !openInNewTab(url)) {
        showPluginNotice(m.plugin_link_bloqueado(), false, { href: url });
      }
    } catch (err) {
      // Código conhecido, a frase dele em qualquer status; sem código, a frase do app ou o motivo do 4xx.
      showPluginNotice(pluginFailureText(err, m.plugin_clique_falhou), true);
    }
  }
  async function closePlugin(site: string) {
    if (!modsVisiveis) return;
    try {
      await closePluginPane(sessionName, site, sessionServer());
    } catch (err) {
      showPluginNotice(pluginFailureText(err, m.plugin_fechar_falhou), true);
    }
  }
  // Trocar de aba avisa o servidor. Seguindo o `shown_id`, a aba só muda quando o novo chega; sem ele (servidor
  // antigo), a troca é local, e o 404/405 da rota que ainda não existe não é erro.
  async function showPlugin(site: string) {
    if (!modsVisiveis) return;
    if (!tabFollowsServer(pluginPanes.map((p) => p.id), pluginShownId)) pluginLocalTab = site;
    try {
      await showPluginPane(sessionName, site, sessionServer());
    } catch (err) {
      // Código conhecido, a frase dele em qualquer status; sem código, a frase do app (sem resposta ou 5xx)
      // ou o motivo que o servidor mandou (4xx).
      if (!isMissingRoute(err)) showPluginNotice(pluginFailureText(err, m.plugin_aba_falhou), true);
    }
  }
  // Digitação num `Input` de mod: só a sessão sem terminal aceita (o campo nem fica habilitado nas outras). Cada campo
  // tem a sua fila (`fieldSender`): um pedido em voo por vez, para as teclas chegarem ao mod na ordem.
  const pluginFieldSenders = new Map<string, (kind: PluginInputKind, value: string) => void>();
  function inputPlugin(site: string, field: PluginControl, kind: PluginInputKind, value: string) {
    if (!modsVisiveis) return;
    // A `key` só é única dentro do mod: dois mods com a mesma no mesmo lugar têm campos distintos.
    const id = `${site}\u001f${field.plugin}\u001f${field.key}`;
    let sender = pluginFieldSenders.get(id);
    if (!sender) {
      sender = fieldSender(
        (k, v) => inputPluginField(sessionName, site, field, k, v, sessionServer()),
        // Código conhecido, a frase dele em qualquer status; sem código, a frase do app ou o motivo do 4xx.
        (err) => showPluginNotice(pluginFailureText(err, m.plugin_input_falhou), true),
      );
      pluginFieldSenders.set(id, sender);
    }
    sender(kind, value);
  }
  let pensamentoTimer: ReturnType<typeof setTimeout> | undefined;
  function limparPensamento() {
    clearTimeout(pensamentoTimer);
    pensamentoTimer = undefined;
    pensamentoVivo = '';
  }
  // Chamada de ferramenta cujo pedido ainda está sendo escrito (SSE 'ferramenta'). Mesmo trato do
  // pensamento: quem a tira de cena é o `tool_use` real do transcript.
  let ferramentaViva = $state<{ nome: string; input: Record<string, unknown> } | null>(null);
  let ferramentaTimer: ReturnType<typeof setTimeout> | undefined;
  function limparFerramenta() {
    clearTimeout(ferramentaTimer);
    ferramentaTimer = undefined;
    ferramentaViva = null;
  }
  function dropPreviewSoon() {
    if (previewDropTimer !== undefined || !previewText) return;
    previewDropTimer = setTimeout(() => { previewDropTimer = undefined; previewText = ''; }, 5000);
  }
  function cancelPreviewDrop() {
    clearTimeout(previewDropTimer);
    previewDropTimer = undefined;
  }
  let dockEl: HTMLElement | undefined = $state();
  // Altura real do dock (composer) -> vira padding da lista pra ultima msg sempre limpar o glass.
  let dockH = $state(150);
  let navEl: HTMLElement | undefined = $state();
  // Altura real da navbar (overlay colado no topo) -> --nav-h: padding-top da lista pra 1a msg limpar a
  // navbar e o resto rolar POR BAIXO dela (= efeito glass). Mesmo modelo do dock.
  let navH = $state(56);


  // ── Switcher de sessoes (NavBar -> sheet) + criar nova sem voltar ──────────
  let switcherOpen = $state(false);
  let createOpen = $state(false);
  let usageOpen = $state(false);
  let btwOpen = $state(false);
  let btwPergunta = $state('');
  let gitOpen = $state(false);
  let gitInitialTab = $state<GitTabId>('changes');

  // O listener pertence a este Chat, inclusive em split view e conversa de um par.
  $effect(() => {
    const el = screenEl;
    if (!el) return;
    const abrir = (event: MouseEvent) => {
      const chip = event.target instanceof Element
        ? event.target.closest<HTMLButtonElement>('button.file-citation') : null;
      if (!chip || chip.closest('.chat-screen') !== el) return;
      const path = chip.dataset.filePath;
      if (!path) return;
      event.preventDefault();
      void abrirArquivoCitado(path, Number(chip.dataset.fileLine) || null);
    };
    el.addEventListener('click', abrir);
    return () => el.removeEventListener('click', abrir);
  });

  let aberturaCitada = 0;
  async function abrirArquivoCitado(path: string, linha: number | null) {
    const pedido = ++aberturaCitada;
    const geracao = histGen;
    try {
      let resposta = await resolverCitados(sessionName, [path], sessionServer());
      if (pedido !== aberturaCitada || geracao !== histGen) return;
      let resolvido = resposta.ok[path];
      if (!resolvido && !path.includes('/')) {
        let candidatos = caminhosCitadosPorNome(events, path);
        if (!candidatos.length && (temMaisNoServidor || histGap)) {
          await loadOlderInBackground(geracao);
          if (pedido !== aberturaCitada || geracao !== histGen) return;
          if (histGap === 'failed') {
            filesStore.erro = m.chat_erro_carregar_historico();
            if (!filesInContext) { gitInitialTab = 'files'; gitOpen = true; }
            return;
          }
          candidatos = caminhosCitadosPorNome(events, path);
        }
        if (candidatos.length) {
          resposta = await resolverCitados(sessionName, candidatos, sessionServer());
          if (pedido !== aberturaCitada || geracao !== histGen) return;
          const distintos = new Map(Object.entries(resposta.ok).map(([cru, alvo]) => [alvo.real, { cru, alvo }]));
          const encontrado = distintos.values().next().value;
          if (encontrado) { path = encontrado.cru; resolvido = encontrado.alvo; }
        }
      }
      if (!resolvido) {
        filesStore.erro = m.erro_arq_inexistente();
        if (!filesInContext) { gitInitialTab = 'files'; gitOpen = true; }
        return;
      }
      const abertura = resolvido.relativo === null
        ? filesStore.abrirExterno(path, linha)
        : filesStore.abrir(resolvido.relativo, linha);
      if (!filesInContext) { gitInitialTab = 'files'; gitOpen = true; }
      await abertura;
    } catch (e) {
      if (pedido === aberturaCitada && geracao === histGen) {
        filesStore.erro = formataErro(e) ?? m.erro_arq_inexistente();
        if (!filesInContext) { gitInitialTab = 'files'; gitOpen = true; }
      }
    }
  }
  onDestroy(() => { aberturaCitada++; });
  let runOpen = $state(false);
  let runRunning = $state(false);
  // Só acende o indicador do botão Rodar — nada na tela depende dele pra abrir. Espera a conversa.
  onMount(() => {
    void aoAquecer(sessionName, aquecimento.signal).then((liberado) =>
      liberado !== false && !aquecimento.signal.aborted
        && getRunners(sessionName, sessionServer()).then((r) => (runRunning = !!r.running)).catch(() => {}));
  });
  let previewOpen = $state(false);
  let activityOpen = $state(false);
  // Menu "⋯" do celular: Rodar/Atividade saíram da NavBar pra sobrar largura pro nome da sessão.
  let moreOpen = $state(false);
  let accountsOpen = $state(false);
  let shareOpen = $state(false);
  // Galeria de anexos: "⋯" no celular, botao inline no desktop.
  let anexosOpen = $state(false);
  let limitsOpen = $state(false);  // Task B: sheet de limites de uso Codex (badge da NavBar)
  let askPayload = $state<AskQuestionPayload | null>(null);
  let askOpen = $state(false);
  const codexPlanEvent = $derived.by(() => {
    if (sessionProvider !== 'codex') return null;
    for (let i = events.length - 1; i >= 0; i--) {
      const event = events[i];
      if (event.kind === 'user_msg' && !event.id.startsWith('queued-')) return null;
      if (event.kind === 'assistant_msg' && event.text) {
        const plan = proposedPlan(event.text);
        if (plan) return { id: event.id, plan };
      }
    }
    return null;
  });
  const codexPlan = $derived(codexPlanEvent?.plan ?? null);

  async function implementCodexPlan(plan: string) {
    if (currentState !== 'idle' || plan !== codexPlan) throw new Error(m.chat_plan_indisponivel());
    await requestCodexPlanImplementation(sessionName, sessionServer());
  }
  // Pergunta nativa sintetizada do transcript (Pi: tool `question`; Kimi: `AskUserQuestion`): qual
  // tool_use_id abriu o sheet e qual o usuario ja DISPENSOU sem responder (fechou o sheet -> nao
  // reabre; o OptionButtons cru, lido do pane, fica como fallback). null = nenhuma.
  let askPiId = $state<string | null>(null);
  let askPiDismissed = $state<string | null>(null);
  // Viewport largo → pergunta vira card inline no chat (contexto visível); estreito → bottom-sheet.
  let isWide = $state(typeof window !== 'undefined' && window.matchMedia('(min-width: 768px)').matches);
  onMount(() => {
    const mq = window.matchMedia('(min-width: 768px)');
    const on = () => (isWide = mq.matches);
    mq.addEventListener('change', on);
    const mqLargo = window.matchMedia('(min-width: 1280px)');
    const onLargo = () => {
      // Ownership do visor do Chat (B1, rodada 5): quem garante a marca e a ORDEM destas duas
      // linhas — a de cima le visorAberto (derivada do isDesktopLargo ANTERIOR) e so a de
      // baixo escreve o valor novo. Invertidas, a derivada recalcularia no mesmo flush e a
      // marca nunca seria capturada: o Git do desktop sem contexto compartilha o MESMO
      // FilesStore, e sem a marca a transicao largo->estreito limparia a selecao do Git e
      // focaria o Composer atras do modal aberto. So o visor DO CHAT (filesInContext com
      // selecao) captura a marca.
      if (!mqLargo.matches && visorAberto) chatVisorEsteveAberto = true;
      isDesktopLargo = mqLargo.matches;
    };
    mqLargo.addEventListener('change', onLargo);
    // O teto do painel é função da largura da janela: encolher a janela invalida uma largura que
    // era legítima — reaplica o clamp na hora (sem salvar: a escolha grande volta no monitor
    // grande). Mesma régua da carga em tela menor.
    const onResize = () => reclamparLargura();
    window.addEventListener('resize', onResize);
    return () => {
      mq.removeEventListener('change', on);
      mqLargo.removeEventListener('change', onLargo);
      window.removeEventListener('resize', onResize);
    };
  });
  let polledSessions = $state<SessionInfo[]>([]);
  const allSessions = $derived<SessionInfo[]>(
    desktop
      ? sessionsStore.sessionsForServer(servidorDaCauda)
      : polledSessions,
  );
  // Servidores fora do ar, só pra folha de "Nova sessão" não oferecer máquina desligada. LÊ o store
  // sem `retain`: leitura não abre stream nenhum, então a regra do comentário abaixo continua de pé.
  // Consequência assumida: no celular nenhuma view de lista fica montada junto com o Chat, então o
  // store está vazio aqui e o conjunto sai vazio — o seletor volta a mostrar todos, como antes. No
  // desktop a Sidebar está sempre montada e o filtro vale.
  const servidoresOffline = $derived(
    new Set(sessionsStore.byServer.filter((b) => b.error).map((b) => b.server.id)),
  );
  // Detalhe do plano (Task 5b): NÃO usa o sessionsStore (mesmo motivo do loopChip acima — reter o
  // store aqui abriria 1 stream de lista por servidor no celular). No desktop a Sidebar já retém
  // esse store; no celular `allSessions` continua vindo do poll local.
  const planSession = $derived(allSessions.find((s) => s.name === sessionName) ?? null);
  let planDetail = $state<PlanDetail | null>(null);
  let planLoading = $state(false);
  let planError = $state(false);
  // Chave do detalhe que está em `planDetail` agora. `let` cru (não $state) de propósito: só serve
  // pra comparar dentro do efeito — se fosse reativo, o efeito leria e escreveria a mesma coisa.
  let planDetailKey: string | null = null;
  // Nome do plano como PRIMITIVO, não o objeto `planSession` — mesmo bug do `pairPeersKey` umas
  // linhas abaixo: `allSessions` troca de referência a cada atualização da lista, então um
  // $effect que lê `planSession?.plan_name` direto re-executava mesmo com o mesmo
  // plano (medido: 4 fetches em 4 polls idênticos). O /plan devolve o markdown inteiro (66 KB
  // neste repo) e passa pelo mesmo scan de tmux+/proc do registry que o poll da lista — refazer
  // isso a cada 5s dobrava a taxa de scan e ~47 MB/h de tráfego à toa no celular via Tailscale.
  const planName = $derived(planSession?.plan_name ?? null);
  // Primitivo, pelo mesmo motivo do `planName`: `allSessions` troca de referência a cada lista.
  const pluginServersKey = $derived((planSession?.plugin_tool_servers ?? []).join('\n'));
  const pluginServers = $derived(pluginServersKey ? pluginServersKey.split('\n') : []);
  // Busca só quando o plano MUDA de nome E o painel que o mostra PODE estar visível — os MESMOS
  // sinais que já decidem a renderização (`desktop && showContextPanel` no DesktopSessionContext;
  // `activityOpen` na ActivitySheet mobile). Sem isto o fetch rodava até com a sessão em split/
  // dentro do PairChatModal (nested), onde nenhum dos dois painéis chega a montar.
  const planPanelVisible = $derived((desktop && showContextPanel) || (!desktop && activityOpen));
  // Nome + quantos steps já foram marcados. O nome sozinho não bastava: no desktop o
  // DesktopSessionContext fica montado o tempo todo, então o efeito rodava UMA vez e a lista de ✓
  // congelava enquanto a barra (que vem do poll da lista) continuava andando. Com o `plan_done`
  // dentro da chave, o detalhe é refeito quando um step muda — e só aí, não a cada poll de 5s.
  const planKey = $derived(planName ? `${planName}:${planSession?.plan_done ?? 0}` : null);
  $effect(() => {
    const key = planKey;
    if (!key) { planDetail = null; planDetailKey = null; planError = false; return; }
    // Plano trocou com o painel fechado: joga o detalhe velho fora ANTES do gate de visibilidade,
    // senão ao reabrir o painel mostra o nome/barra do plano novo sobre as Tasks do plano velho
    // (o `{#if loading && !detail}` do PlanPanel não salva — `detail` não está null).
    if (planDetailKey !== key) { planDetail = null; planDetailKey = null; }
    else return;                     // já temos o detalhe desta chave: reabrir o painel não refaz
    if (!planPanelVisible) return;   // plano existe, mas nada o mostra agora: não busca à toa
    planLoading = true;
    planError = false;
    // Painel docado no desktop: este GET (105 KB de markdown) saía junto do histórico. Espera a
    // conversa pintar, como os outros aquecimentos.
    aoAquecer(sessionName, aquecimento.signal).then((liberado) =>
      liberado !== false && !aquecimento.signal.aborted ? getPlan(sessionName, sessionServer()) : null)
      .then((d) => {
        if (aquecimento.signal.aborted || planKey !== key) return;
        planDetail = d;
        planDetailKey = key;
        planLoading = false;
      })
      .catch((e) => {
        // 404 (sem plano) o getPlan já devolve como null; aqui é falha de verdade — 500, rede,
        // token vencido. Não pode virar "sem detalhe" mudo: loga e o painel diz que não deu.
        console.error('/plan falhou', e);
        if (planKey !== key) return;
        planDetail = null;
        planDetailKey = null;
        planError = true;
        planLoading = false;
      });
  });
  // Bolha sendo encaminhada pra outra sessao (long-press/hover ↗); null = sheet fechado.
  let forwardText = $state<string | null>(null);
  // Pareamento ("trabalhando juntas"): sheet + par atual derivado da lista já carregada.
  let pairOpen = $state(false);
  let orqOpen = $state(false);
  // Folha "Orquestração" da sessão orq, para onde o painel lateral não aparece.
  let orqPanelOpen = $state(false);
  // Aquece o painel de Orquestração ao ENTRAR na sessão: o GET da política lê o disco e já foi
  // medido em ~3s frio, então buscá-lo no toque do botão é o que fazia o painel abrir em spinner.
  // Mesmo padrão do prefetch de modelos no Composer.
  // DEPOIS do histórico (ver lib/aquecimento): disparado junto, esse mesmo GET de 3s era o maior
  // ladrão da abertura — a conversa esperava a política que ninguém tinha pedido ainda.
  $effect(() => {
    const sn = sessionName;
    void aoAquecer(sn, aquecimento.signal).then((liberado) => {
      if (liberado !== false && !aquecimento.signal.aborted) prefetchOrq(sn, sessionServer());
    });
  });
  // Membro do grupo aberto no modal (null = fechado). É string, não lista, de propósito: um modal
  // por vez mantém o teto em 2 SSE (este chat + o do par) e o navegador corta em ~6 por host.
  let peerChat = $state<string | null>(null);
  // Grupo de trabalho: os OUTROS membros (null = sem grupo). Estado vivo só quando o grupo tem 1
  // par (bolinha de 1 sessão faz sentido; de N vira ruído).
  const pairPeers = $derived(allSessions.find((s) => s.name === sessionName)?.pair_peers ?? null);
  // Chave PRIMITIVA do grupo: pair_peers é um array NOVO por referência a cada atualização —
  // efeitos que dependessem do array re-rodavam sem o grupo ter mudado (toggle se
  // autodesligava, sheet resetava). String igual não re-notifica.
  const pairPeersKey = $derived(pairPeers?.join(',') ?? '');
  const pairedState = $derived(pairPeers?.length === 1
    ? (allSessions.find((s) => s.name === pairPeers[0])?.state ?? null) : null);

  async function openSwitcher() {
    switcherOpen = true;
    await loadSessionsForNav();
  }

  function pickSession(name: string) {
    switcherOpen = false;
    if (name !== sessionName) onNavigateToChat(name);
  }

  function startNew() {
    switcherOpen = false;
    bastaoAlvo = null;
    createOpen = true;
  }

  // Passagem de bastão pelo "⋯" do celular (a lista mobile não tem menu por sessão). Mesma folha de
  // criar, aberta pra CONTINUAR esta conversa; o cwd sai da linha da sessão na lista agregada.
  let bastaoAlvo = $state<{ name: string; cwd: string; serverId: string } | null>(null);
  function passarBastaoDaqui() {
    bastaoAlvo = { name: sessionName, cwd: planSession?.cwd ?? '', serverId: chatServerId };
    createOpen = true;
  }

  // Voz ao vivo: as folhas desta conversa, pelos mesmos caminhos dos botões.
  $effect(() => liveVoiceStore.registerActions({
    'new-session': () => { startNew(); return true; },
    terminal: () => abrirTerminalReal() || m.live_voice_action_no_terminal(),
    git: () => { gitOpen = true; return true; },
    activity: () => { if (desktop) ctxPanel.aba = 'atividade'; else activityOpen = true; return true; },
    'panel-close': () => {
      if (!xtermOpen && !gitOpen && !activityOpen && !mirrorOpen) return m.live_voice_action_not_open();
      xtermOpen = false; gitOpen = false; activityOpen = false; mirrorOpen = false;
      return true;
    },
  }));

  async function handleCreate(name: string, cwd?: string, configDir?: string | null, provider?: Provider,
                              engine?: string | null, model?: string | null, effort?: string | null,
                              permissionMode?: string | null, ompProfile?: string | null,
                              headless?: boolean, subagentModel?: string | null, jev?: boolean,
                              _worktree?: unknown, opening?: SessionOpeningExtras) {
    await createSession(name, cwd, configDir, provider, engine, model, effort, permissionMode, ompProfile, null, headless, subagentModel, jev,
                        undefined, opening);
    onNavigateToChat(name);
  }

  // ── Atalhos de teclado (so desktop) ────────────────────────────────────────
  let composerRef = $state<{ focus: () => void; ditarAnexo: (arquivo: string) => void;
                            caretToEnd: (focusField?: boolean) => Promise<void>;
                            preencherComando: (n: string) => Promise<boolean>;
                            prefillText: (t: string) => Promise<boolean> } | undefined>();

  // Anexo de audio de volta pro ditado: o Composer transcreve o arquivo que ja esta no servidor
  // (`?arquivo=`) e abre a barra de versoes. Falha aparece no proprio composer.
  function usarAnexoNoDitado(f: UploadFile) {
    composerRef?.ditarAnexo(f.filename);
  }

  // Ditado que chega com o Chat montado e o Composer fora (sessão morta, janela de recriação):
  // junta ao campo, senão o $effect do rascunho gravaria o campo por cima do texto guardado.
  // Registrado antes do Composer, que fica por último e recebe quando está montado.
  // svelte-ignore state_referenced_locally
  const soltarReceptorDoChat = dictations.receive(chatServerId, sessionName, {
    accepts: () => !composerRef && rascunhoConferido,
    deliver: (e) => {
      const t = e.result!.text.trim();
      composerText = composerText.trim() ? `${composerText.trimEnd()} ${t}` : t;
    },
  });
  onDestroy(soltarReceptorDoChat);
  $effect(() => {
    if (composerRef || !rascunhoConferido) return;
    queueMicrotask(() => dictations.redeliver(chatServerId, sessionName));
  });

  // No desktop, a Sidebar já mantém esta lista viva por SSE. No celular, onde ela não fica montada
  // junto com o Chat, o poll de 5s alimenta navegação e a pílula "N aguardando".
  let navInFlight = false;   // socket pendurado empilhava 1 fetch por tick de 5s ate esgotar o host
  async function loadSessionsForNav() {
    if (desktop || navInFlight) return;
    navInFlight = true;
    try { polledSessions = await getSessions(sessionServer()); } catch { /* sem lista -> setas/pilula viram no-op */ }
    finally { navInFlight = false; }
  }
  onMount(() => {
    if (desktop) return;
    loadSessionsForNav();
    const id = setInterval(loadSessionsForNav, 5000);
    return () => clearInterval(id);
  });

  function switchRelative(delta: number) {
    const names = allSessions.map((s) => s.name);
    if (names.length < 2) { loadSessionsForNav(); return; }
    const i = names.indexOf(sessionName);
    const next = names[((i < 0 ? 0 : i + delta) + names.length) % names.length];
    if (next && next !== sessionName) onNavigateToChat(next);
  }

  // Pilula de triage "N aguardando" (mobile only, feature #4): conta e pula direto pra proxima
  // sessao awaiting_input (wrap-around), reusando o MESMO onNavigateToChat do switchRelative acima
  // — so a escolha do alvo muda (filtrada+ordenada por nextAwaiting em vez de delta sequencial).
  // $derived de allSessions -> nunca cacheia a contagem; some sozinha quando ninguem mais aguarda.
  const awaitingCount = $derived(countAwaiting(allSessions));
  function goNextAwaiting() {
    const next = nextAwaiting(allSessions, sessionName);
    if (next && next !== sessionName) onNavigateToChat(next);
  }

  const anyOverlayOpen = () =>
    switcherOpen || createOpen || usageOpen || btwOpen || gitOpen || runOpen || previewOpen || activityOpen || limitsOpen || mirrorOpen || xtermOpen || askOpen || moreOpen || anexosOpen || accountsOpen;
  function closeOverlays() {
    switcherOpen = createOpen = usageOpen = btwOpen = gitOpen = runOpen = previewOpen = activityOpen = limitsOpen = moreOpen = anexosOpen = accountsOpen = false;
    if (mirrorOpen) closeMirror();
    xtermOpen = false;
    askOpen = false;
  }

  type ReadingPosition = { top: number; atEnd: boolean };
  let listaRef = $state<{
    paginar: (tecla: 'PageUp' | 'PageDown' | 'Home' | 'End') => void;
    freezeReading: () => ReadingPosition;
    restoreReading: (p: ReadingPosition) => void;
  }>();

  // Modal "Responder ao trecho": a conversa congela ao abrir e volta ao mesmo ponto ao fechar, sem
  // tocar no campo de mensagem (no celular, focar abre o teclado e rola a tela). "Finalizar" é a
  // exceção: leva ao fim da conversa e ao campo.
  let citeReading: ReadingPosition | null = null;
  let citeFinished = false;
  $effect(() => {
    const open = !!citeDialog.request;
    untrack(() => {
      if (open && !citeReading) {
        citeReading = listaRef?.freezeReading() ?? null;
        citeFinished = false;
        return;
      }
      if (open || !citeReading) return;
      const reading = citeReading;
      citeReading = null;
      if (citeFinished) return;
      const restore = () => listaRef?.restoreReading(reading);
      void tick().then(() => requestAnimationFrame(restore));
      // De novo depois que o teclado do celular baixa e o dock é medido outra vez.
      setTimeout(restore, 350);
    });
  });
  function finishCite() {
    citeFinished = true;
    void tick().then(() => requestAnimationFrame(() => {
      listaRef?.paginar('End');
      composerRef?.focus();
    }));
  }

  function onGlobalKey(e: KeyboardEvent) {
    if (!desktop) return;
    // Page Up/Down rolam a conversa até com o cursor no composer; Home/End só fora de campo de
    // texto (dentro dele movem o cursor). Nada disso com diálogo, overlay ou o visor por cima.
    if ((e.key === 'PageUp' || e.key === 'PageDown' || e.key === 'Home' || e.key === 'End')
        && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && !visorAberto && !anyOverlayOpen()
        && !document.querySelector('[role="dialog"]:not(.board-overlay)')) {
      const alvo = e.target as HTMLElement | null;
      const noCampo = !!alvo && (alvo.tagName === 'INPUT' || alvo.tagName === 'TEXTAREA' || alvo.isContentEditable);
      const noComposer = alvo?.tagName === 'TEXTAREA' && !!alvo.closest('.composer');
      if ((e.key === 'Home' || e.key === 'End') ? !noCampo : (!noCampo || noComposer)) {
        e.preventDefault();
        e.stopImmediatePropagation();
        listaRef?.paginar(e.key);
        return;
      }
    }
    const mod = e.ctrlKey || e.metaKey;
    if (e.key === 'Escape' && anyOverlayOpen()) {
      // Dialog/sheet components own Escape at their boundary. If the event
      // originated inside one, do not let this page-level fallback dismiss
      // every tracked overlay behind it.
      const target = e.target;
      if (target instanceof Element && target.closest('[role="dialog"]')) return;
      if (e.defaultPrevented) return;
      e.preventDefault();
      closeOverlays();
      return;
    }
    // O visor do arquivo (Task 11) fecha com Esc, como um sheet — sem véu, é a saída de teclado
    // que espelha o × e o "voltar à conversa". Overlay aberto por cima tem prioridade (bloco
    // acima): o Esc fecha o sheet primeiro, o próximo fecha o visor.
    if (e.key === 'Escape' && visorAberto) {
      e.preventDefault();
      fecharVisor();
      return;
    }
    if (mod && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      e.stopPropagation();
      if (onOpenWorkspacePalette) onOpenWorkspacePalette();
      else openSwitcher();
      return;
    }
    if (mod && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      e.preventDefault(); switchRelative(e.key === 'ArrowDown' ? 1 : -1); return;
    }
    // e.repeat: segurar o atalho alternaria pause/play em rajada (o loading guard so protege o
    // inicio). stopImmediatePropagation: com 2 Chats montados (split view do DesktopShell), os dois
    // onGlobalKey receberiam o MESMO keydown — dois toggle() se anulavam (pause->play no mesmo
    // evento) e dois ouvirTexto() disparavam juntos. O primeiro Chat montado vence; e
    // deterministico, embora no split o atalho sempre aja no painel principal.
    if (mod && e.shiftKey && e.code === 'Space') {
      if (e.repeat || !segredos.podeLer()) return;   // sem chave/comando de voz: atalho nem existe
      e.preventDefault();
      e.stopImmediatePropagation();
      ouvirUltimaRespostaVisivel();
      return;
    }
    const el = e.target as HTMLElement | null;
    const typing = !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);
    if (typing) return;   // "/" foca o composer so quando NAO ja digitando num campo
    if (e.key === '/') {
      // Modal aberto (BottomSheet role=dialog): o foco e dele — mesmo guard do Composer/DesktopShell.
      if (document.querySelector('[role="dialog"]:not(.board-overlay)')) return;
      e.preventDefault();
      composerRef?.focus();
    }
  }

  // Atalho "ouvir a resposta" (desktop, Ctrl/Cmd+Shift+Espaco): toca a ultima bolha de assistente
  // VISIVEL na tela — se o usuario rolou pra cima pra reler uma resposta antiga, e ELA que toca,
  // nao a mais recente do transcript. Sem nenhuma visivel (scroll num trecho so de ferramentas),
  // cai na ultima do DOM. Ja tocando, o atalho vira pause/continua em vez de empilhar outra leitura.
  // Toca "como esta" (ouvirTexto direto, sem Groq): textoFalavelComCodigo ja troca <pre> por
  // "trecho de codigo omitido", entao o atalho nao gasta LLM. Quem quer "explicar o codigo" segue
  // tendo o botao da bolha, que abre o painel de opcoes.
  function ouvirUltimaRespostaVisivel() {
    // Mesmo guard do DesktopShell: sheet/modal aberto por cima -> o atalho nao dispara "por tras".
    // (O overlay do board usa role="region", nem casa com o seletor — o :not(.board-overlay) e
    // cinto-e-suspensorios pro dia que ele virar dialog.)
    if (document.querySelector('[role="dialog"]:not(.board-overlay)')) return;
    if (ttsPlayer.loading) return;                 // sintese em voo: nem pausa nem comeca outra
    if (ttsPlayer.active) { ttsPlayer.toggle(); return; }
    const lista = screenEl?.querySelector('.message-list');
    const bolhas = lista
      ? [...lista.querySelectorAll<HTMLElement>('.assistant-msg:not(.preview) .prose')]
      : [];
    // O limite inferior desconta o dock (dockH, medido pelo Chat): uma bolha escondida ATRAS do
    // composer nao conta como visivel — tocar uma mensagem que a pessoa nao consegue ver era o bug.
    const limiteInf = window.innerHeight - (dockH || 0);
    const visiveis = bolhas.filter((b) => {
      const r = b.getBoundingClientRect();
      return r.bottom > 0 && r.top < limiteInf;
    });
    const alvo = visiveis.at(-1) ?? bolhas.at(-1);
    if (!alvo) {
      // Chat vazio ou so mensagens tuas: o atalho nao pode morrer em silencio (regra do projeto) —
      // unlock() monta a barra e o fail() deixa o motivo nela.
      ttsPlayer.unlock('');
      ttsPlayer.fail(m.chat_tts_sem_resposta());
      return;
    }
    const { texto } = textoFalavelComCodigo(alvo);
    ouvirTexto(texto, (msg) => Promise.resolve(window.confirm(msg)), '');
  }

  // Provider desta sessao (allSessions ja carregada pro switcher/nav — sem round-trip extra).
  // "claude" e o caso comum e some do header; os demais ganham badge (providerBadge abaixo) e o
  // "codex" alem disso esconde controles Claude-only.
  const sessionProvider = $derived(allSessions.find((s) => s.name === sessionName)?.provider);
  // Orquestrador sem LLM: não recebe texto nem interrupção. O rodapé leva ao árbitro atual.
  const orqSession = $derived(isOrq({ provider: sessionProvider }));
  const orqArbiter = $derived(allSessions.find((s) => s.name === sessionName)?.orq_arbiter ?? null);
  const orqServer = $derived(listServers().find((s) => s.id === chatServerId));
  // Claude sem terminal: não há pane, então nada de painel de terminal, espelho ou shell.
  // O stream da sessão diz primeiro: no celular a lista é a do servidor ativo e chega por poll.
  // Com stream, só ele: depois de trocar de modo a lista ainda diz o modo antigo por um poll.
  const sessionHeadless = $derived(stateEvent ? stateEvent.headless === true
    : allSessions.find((s) => s.name === sessionName)?.headless === true);
  const modoTrocavel = $derived(sessionProvider === 'claude' || sessionProvider === 'codex');
  let trocandoModo = $state(false);
  // A troca reinicia o processo da sessão e muda onde ela vive; um clique no botão errado ("Abrir
  // no terminal" ao lado de Navegador/Rodar) fazia isso sem aviso. Confirma antes, dizendo o quê.
  let confirmaModo = $state(false);
  function trocarModo() {
    if (trocandoModo || currentState !== 'idle') return;
    confirmaModo = true;
  }
  async function executarTrocaModo() {
    if (trocandoModo || currentState !== 'idle') return;
    trocandoModo = true;
    try {
      await setModoExecucao(sessionName, sessionHeadless, sessionServer());
      await loadSessionsForNav();
    } catch (err) {
      mostrarAviso(err);
    } finally {
      trocandoModo = false;
    }
  }
  // Recarregar (Claude): recicla o processo na mesma conversa pra ele reler MCP, hooks e settings;
  // com terminal, o pane reabre com o comando de hoje. O motivo só existe sem terminal (vem do
  // backend no `state`); sem motivo a ação fica só no menu.
  const recarregavel = $derived(sessionProvider === 'claude');
  const recarregarMotivo = $derived(recarregavel && sessionHeadless ? (stateEvent?.recarregar_motivo ?? null) : null);
  let recarregando = $state(false);
  // Dispensar a pill: reciclar o processo é escolha da pessoa (pode não querer agora, não precisar
  // do que mudou, ou ser falso alarme), e até dispensar o aviso ficava em cima do composer o tempo
  // todo. Dispensa é da TELA, não do aviso: no desktop ele continua no painel de contexto, e no
  // celular a ação segue no menu. Gravada porque o iOS recarrega o PWA sozinho e uma marca em
  // memória sumiria sem a pessoa fazer nada.
  // Vale enquanto ESTE aviso durar: some junto com o motivo, e um aviso novo depois disso volta a
  // aparecer. Guardar o motivo pra comparar não serviria — o backend só tem um ("config"), então
  // toda mudança seguinte seria igual à dispensada e a pill ficaria muda pra sempre. É também o
  // que impede a dispensa de vazar pra uma sessão futura de mesmo nome: sem motivo, ela se apaga.
  // svelte-ignore state_referenced_locally
  const recargaKey = `cp-recarga-dispensada:${sessionName}`;
  let recargaDispensada = $state(
    (() => { try { return localStorage.getItem(recargaKey) === '1'; } catch { return false; } })(),
  );
  function esquecerDispensaRecarga() {
    recargaDispensada = false;
    // Armazém que recusa o remove deixa a marca presa e um aviso futuro nasceria dispensado. É
    // o mesmo armazém que recusaria o set, então não há dispensa gravada a limpar na prática.
    try { localStorage.removeItem(recargaKey); } catch { /* sem storage */ }
  }
  $effect(() => {
    // Motivo null vale como "resolvido" só depois que as DUAS fontes chegaram: o primeiro evento
    // do SSE (`stateEvent`) e a lista de sessões, de onde sai o provider que decide se esta sessão
    // é recarregável. Qualquer uma faltando, null é falta de notícia — e apagar aí desfaria a
    // dispensa a cada mount, inclusive no recarregamento que o iOS faz sozinho, que é justamente
    // por quem a marca é gravada. São conexões independentes: nenhuma garante chegar primeiro.
    if (!stateEvent || !allSessions.some((s) => s.name === sessionName)) return;
    if (!recarregarMotivo && recargaDispensada) esquecerDispensaRecarga();
  });
  function dispensarRecarga() {
    recargaDispensada = true;
    try { localStorage.setItem(recargaKey, '1'); } catch { /* sem storage: vale só nesta aba */ }
  }
  // Codex preso tentando falar com o provedor, ou mensagem presa com a sessão sem terminal surda
  // (Reabrir do painel "Na fila"): o turno nunca fecha, então reinicia trabalhando.
  async function reiniciarCodex() {
    if (recarregando) return;
    recarregando = true;
    try {
      await recarregarSessao(sessionName, sessionServer());
    } catch (err) {
      mostrarAviso(err);
    } finally {
      recarregando = false;
    }
  }
  async function recarregar() {
    if (recarregando || currentState !== 'idle') return;
    recarregando = true;
    try {
      await recarregarSessao(sessionName, sessionServer());
      esquecerDispensaRecarga();   // recarregou: não há mais o que dispensar
    } catch (err) {
      mostrarAviso(err);
    } finally {
      recarregando = false;
    }
  }
  // Motor da sessão (null = conta Anthropic) — o Composer usa no placeholder ("Mensagem para …").
  const sessionEngine = $derived(allSessions.find((s) => s.name === sessionName)?.engine ?? null);
  // Transcript desta sessão: a chave da cauda em cache (ver queries.ts). Nulo enquanto a lista não
  // chegou ou a sessão ainda não tem transcript — aí não há cauda a ler nem a guardar.
  const sessionJsonl = $derived(allSessions.find((s) => s.name === sessionName)?.jsonl ?? null);
  const isCodex = $derived(sessionProvider === 'codex');
  const sessionTracked = $derived(allSessions.find((s) => s.name === sessionName)?.tracked);
  // Kimi "sem id" e o estado NORMAL pre-1o-prompt: o Kimi so cria a sessao (id + wire.jsonl) no
  // primeiro envio. /history e /events 404am ate la — NAO e erro: o chat mostra um hint e o composer
  // segue usavel (o POST /input vai por tmux, nao precisa de jsonl). `kimiSemTranscript` cobre a
  // janela em que o 404 do /history chegou ANTES da lista reportar tracked=false (poll de 5s) —
  // mas tracked=true sempre desempata (transcript existe, por mais que o 404 tenha vindo antes).
  let kimiSemTranscript = $state(false);
  const kimiPreNascimento = $derived(sessionProvider === 'kimi'
    && (sessionTracked === false || (kimiSemTranscript && sessionTracked !== true)));
  // Codex antes da thread: mesma familia do kimiPreNascimento, com uma diferenca que muda o texto
  // da tela — aqui o composer NAO resolve. O id vem da thread, e a TUI so a abre depois de o
  // usuario responder o que ela estiver perguntando (a aprovacao dos hooks da integracao nativa e
  // o caso comum). Quem tira a sessao do lugar e o TERMINAL, entao e pra ele que a tela aponta.
  const codexPreThread = $derived(sessionProvider === 'codex' && sessionTracked === false);
  // Pergunta/opcoes vem da LISTA (poll de 5s), nao do SSE: sem thread nao ha /events pra esta
  // sessao. A lista raspa o pane so nesse estado e so quando ha seletor na tela (registry).
  const codexEntrada = $derived(codexPreThread ? allSessions.find((s) => s.name === sessionName) : null);
  const currentState = $derived<State>(codexPreThread
    ? codexEntrada?.state === 'awaiting_input' || codexEntrada?.state === 'dead' ? codexEntrada.state : 'working'
    : stateEvent?.state ?? 'idle');
  const codexWaitKey = $derived(codexPreThread && currentState === 'working' ? sessionName : '');
  let codexWaitMs = $state(0);
  $effect(() => {
    if (!codexWaitKey) return;
    const started = Date.now();
    codexWaitMs = 0;
    const timer = setInterval(() => { codexWaitMs = Date.now() - started; }, 1000);
    return () => clearInterval(timer);
  });
  const modoLivre = $derived(currentState === 'idle');
  // A mesma conversa noutra conta Claude: reinicia o processo como a troca de modo, então confirma antes.
  const contaTrocavel = $derived(sessionProvider === 'claude' && !sessionEngine);
  let trocandoConta = $state(false);
  let contaAlvo = $state<AccountTarget | null>(null);
  // O texto da confirmação fica no último alvo: zerado no fechamento, o título sumiria durante a animação de saída.
  let contaMostrada = $state<AccountTarget | null>(null);
  function pedirTrocaConta(conta: AccountTarget) {
    if (trocandoConta || currentState !== 'idle') return;
    contaAlvo = contaMostrada = conta;
  }
  // Sessão encerrada some da lista: guarda a última leitura para o "Retomar" saber transcript e conta.
  let ultimaInfo = $state<SessionInfo | null>(null);
  $effect(() => {
    const s = sessaoAtual;
    if (s) ultimaInfo = s;
    else if (ultimaInfo && ultimaInfo.name !== sessionName) ultimaInfo = null;
  });
  $effect(() => { void sessionName; retomarErro = ''; });
  const refRetomar = $derived((ultimaInfo?.provider ?? 'claude') === 'claude' ? archiveRefFromJsonl(ultimaInfo?.jsonl) : null);
  let retomando = $state(false);
  let retomarErro = $state('');
  let retomarNoutra = $state(false);
  async function retomar(configDir?: string | null) {
    const ref = refRetomar;
    if (!ref || retomando) return;
    retomando = true;
    retomarErro = '';
    const conta = ultimaInfo?.conta;
    const dir = configDir ?? (conta?.startsWith('claude:') ? conta.slice('claude:'.length) : null);
    try {
      const info = await resumeArchivedConversation(ref.project, ref.sessionId, ultimaInfo?.engine ?? null, dir,
        'claude', null, sessionServer());
      window.location.hash = `#/chat/${encodeURIComponent(chatServerId ?? '')}/${encodeURIComponent(info.name)}`;
    } catch (e) {
      retomarErro = e instanceof Error ? e.message : m.arquivo_retomar_erro();
    } finally {
      retomando = false;
    }
  }
  // Sessão com motor GPT: as contas ChatGPT do proxy entram no cartão, como no nativo.
  let contasMotor = $state<CliProxyAccount[] | null>(null);
  let avisoContasMotor = $state<string | null>(null);
  let contaMotorAlvo = $state<CliProxyAccount | null>(null);
  $effect(() => {
    if (desktop || !accountsOpen || !sessionEngine) { if (!sessionEngine) { contasMotor = null; avisoContasMotor = null; } return; }
    const engine = sessionEngine;
    const srv = sessionServer();
    (srv ? getEnginesForServer(srv) : getEngines())
      .then((r) => {
        contasMotor = (r.motores[engine]?.cliproxy_accounts ?? []).filter((a) => !!a.account && /^codex:./.test(a.credential_id));
        avisoContasMotor = r.motores[engine]?.cliproxy_warning ?? null;
      })
      .catch(() => { contasMotor = null; avisoContasMotor = null; });
  });
  const contaMotorAtiva = $derived(contasMotor?.find((a) => a.credential_id === sessaoAtual?.conta)?.account ?? null);
  async function executarTrocaContaMotor() {
    const alvo = contaMotorAlvo;
    contaMotorAlvo = null;
    if (!alvo || trocandoConta || currentState !== 'idle') return;
    trocandoConta = true;
    try {
      await setSessionEngineAccount(sessionName, alvo.account, sessionServer());
      await loadSessionsForNav();
    } catch (err) {
      mostrarAviso(err);
    } finally {
      trocandoConta = false;
    }
  }
  async function executarTrocaConta() {
    const alvo = contaAlvo;
    if (!alvo || trocandoConta || currentState !== 'idle') return;
    trocandoConta = true;
    try {
      await setSessionAccount(sessionName, alvo.path, sessionServer());
      await loadSessionsForNav();
    } catch (err) {
      mostrarAviso(err);
    } finally {
      trocandoConta = false;
    }
  }
  let claudePlanDiscovery = $state<ClaudePlanDiscovery | null>(null);
  let claudePlanDiscoveryLoading = $state(false);
  let claudePlanDiscoveryError = $state('');
  let claudePlanDiscoveryRetry = $state(0);
  let claudePlanDiscoveryKey = '';
  let claudePlanLastState: State | null = null;
  let claudePlanLastRetry = -1;
  let claudePlanGeneration = 0;
  $effect(() => {
    const provider = sessionProvider;
    const identity = `${chatServerId}\0${sessionName}`;
    const state = currentState;
    const retry = claudePlanDiscoveryRetry;
    if (provider !== 'claude') {
      claudePlanGeneration++;
      claudePlanDiscovery = null;
      claudePlanDiscoveryLoading = false;
      claudePlanDiscoveryError = '';
      claudePlanDiscoveryKey = '';
      claudePlanLastState = null;
      claudePlanLastRetry = -1;
      return;
    }
    if (identity !== claudePlanDiscoveryKey) {
      claudePlanGeneration++;
      claudePlanDiscoveryKey = identity;
      claudePlanDiscovery = null;
      claudePlanDiscoveryError = '';
      claudePlanLastState = null;
      claudePlanLastRetry = -1;
    }
    const previous = claudePlanLastState;
    const retryChanged = retry !== claudePlanLastRetry;
    claudePlanLastState = state;
    claudePlanLastRetry = retry;
    const first = previous === null;
    const concluded = previous === 'working' && (state === 'idle' || state === 'awaiting_input');
    const answered = previous === 'awaiting_input' && state === 'working';
    if (answered) {
      claudePlanGeneration++;
      claudePlanDiscovery = null;
      claudePlanDiscoveryLoading = false;
      claudePlanDiscoveryError = '';
      return;
    }
    if (!first && !concluded && !retryChanged) return;
    const request = ++claudePlanGeneration;
    claudePlanDiscoveryLoading = true;
    claudePlanDiscoveryError = '';
    getSessionPlanPreview(sessionName, false, sessionServer())
      .then((value) => {
        if (request !== claudePlanGeneration) return;
        claudePlanDiscovery = value as ClaudePlanDiscovery | null;
        claudePlanDiscoveryLoading = false;
      })
      .catch(() => {
        if (request !== claudePlanGeneration) return;
        claudePlanDiscovery = null;
        claudePlanDiscoveryLoading = false;
        claudePlanDiscoveryError = m.chat_plan_erro();
      });
  });
  // Sem terminal não existe o diálogo de ExitPlanMode da TUI: em modo `plan` a CLI ainda grava o
  // plano em ~/.claude/plans (a descoberta acha o arquivo e ancora na última resposta), mas
  // ninguém pergunta "implementar?". O card ganha o botão: volta pro modo anterior (ou
  // acceptEdits) e manda o pedido. Sem arquivo descoberto, a última resposta do turno é o plano.
  // Com `ExitPlanMode` pendente a CLI pergunta, sim: a aprovação é o seletor, e o plano vem no
  // estado. O card ancora na chamada da ferramenta e só mostra o plano, sem botão de implementar.
  // Vale com e sem terminal: o diálogo da TUI chega no mesmo formato.
  const headlessPlanoPendente = $derived(currentState === 'awaiting_input'
    ? stateEvent?.claude_plan_pending ?? null : null);
  const headlessPlanEvent = $derived.by(() => {
    const pendente = headlessPlanoPendente;
    if (pendente) {
      for (let i = events.length - 1; i >= 0; i--) {
        const event = events[i];
        if (event.kind === 'user_msg' && !event.id.startsWith('queued-')) return null;
        if (event.kind === 'tool_use' && event.tool_name === 'ExitPlanMode'
            && (!pendente.tool_use_id || event.tool_use_id === pendente.tool_use_id)) {
          const doEvento = event.tool_input?.plan;
          return { id: event.id, plan: pendente.plan || (typeof doEvento === 'string' ? doEvento : '') };
        }
      }
      return null;
    }
    if (!sessionHeadless || stateEvent?.claude_permission_mode !== 'plan' || currentState !== 'idle') return null;
    const anchor = claudePlanDiscovery?.anchor_id ?? null;
    for (let i = events.length - 1; i >= 0; i--) {
      const event = events[i];
      if (event.kind === 'user_msg' && !event.id.startsWith('queued-')) return null;
      if (event.kind === 'assistant_msg' && event.text && !event.id.startsWith('local-')
          && (!anchor || event.id === anchor)) {
        return { id: event.id, plan: event.text };
      }
    }
    return null;
  });
  const headlessPlan = $derived(headlessPlanEvent?.plan ?? null);

  async function implementHeadlessPlan(plan: string) {
    if (currentState !== 'idle' || plan !== headlessPlan) throw new Error(m.chat_plan_indisponivel());
    await setPermissionMode(sessionName, stateEvent?.claude_previous_non_plan || 'acceptEdits', sessionServer());
    try {
      await handleSend(m.chat_plan_pedido(), false, true);
    } catch (err) {
      // Pedido não saiu: a sessão não pode ficar fora do modo plan sem ter implementado nada.
      await setPermissionMode(sessionName, 'plan', sessionServer()).catch(() => {});
      throw err;
    }
  }
  const planAnchorId = $derived.by(() => {
    if (sessionProvider === 'codex') return codexPlanEvent?.id ?? null;
    if (sessionHeadless || headlessPlanoPendente) return headlessPlanEvent?.id ?? null;
    if (sessionProvider !== 'claude') return null;
    const id = claudePlanDiscovery?.anchor_id;
    if (!id) return null;
    for (let i = events.length - 1; i >= 0; i--) {
      const event = events[i];
      if (event.kind === 'user_msg' && !event.id.startsWith('queued-')) return null;
      if (event.id === id) return id;
    }
    return null;
  });
  const planControls = $derived((sessionProvider === 'claude' || planAnchorId) ? {
    eventId: planAnchorId,
    serverId: chatServerId,
    provider: sessionProvider ?? 'claude',
    revision: currentState,
    desktop,
    codexPlan: sessionHeadless || headlessPlanoPendente ? headlessPlan : codexPlan,
    disabled: currentState !== 'idle' || pending.length > 0,
    onImplement: sessionHeadless ? implementHeadlessPlan : implementCodexPlan,
    discovery: sessionProvider === 'claude' ? (planAnchorId && !headlessPlanoPendente ? claudePlanDiscovery : null) : undefined,
    aprovacaoPendente: headlessPlanoPendente !== null,
    caminho: headlessPlanoPendente?.path ?? null,
    discoveryLoading: sessionProvider === 'claude' ? claudePlanDiscoveryLoading : false,
    discoveryError: sessionProvider === 'claude' ? claudePlanDiscoveryError : '',
    onRetryDiscovery: sessionProvider === 'claude' ? () => { claudePlanDiscoveryRetry++; } : undefined,
  } : null);
  const codexOpcoes = $derived(codexEntrada?.options ?? []);
  const codexPergunta = $derived(codexEntrada?.question ?? null);
  // O seletor do pane no formato do cartão nativo: uma pergunta, escolha única, opções sem
  // descrição (o pane não tem onde guardar uma).
  // CONGELADO enquanto a sessão não tem thread: a lista repolla a cada 5s, e um poll que volte sem
  // opções (pane ilegível no instante da captura) desmontaria o cartão — junto com a escolha que a
  // pessoa marcou e ainda não enviou. O cartão só sai quando a sessão sai deste estado.
  let codexPayload = $state<AskQuestionPayload | null>(null);
  $effect(() => {
    if (!codexPreThread) { codexPayload = null; return; }
    if (!codexOpcoes.length) return;                     // poll vazio não apaga o que está na tela
    const opts = codexOpcoes.map((label) => ({ label, description: '' }));
    const pergunta = codexPergunta ?? m.chat_sem_thread_codex();
    // Mesma pergunta e mesmas opções: NÃO troca a referência, senão o cartão remonta a cada poll e
    // perde o passo em que a pessoa está.
    const atual = codexPayload?.questions[0];
    if (atual && codexPayload?.interaction_id === codexEntrada?.interaction_id && atual.question === pergunta
        && atual.options.length === opts.length
        && atual.options.every((o, i) => o.label === opts[i].label)) return;
    codexPayload = {
      interaction_id: codexEntrada?.interaction_id,
      questions: [{
        header: m.chat_sem_thread_codex_header(),
        question: pergunta,
        multiSelect: false,
        options: opts,
      }],
    };
  });
  // O cartão devolve índices; o /select conta a partir de 1, como o picker do terminal.
  async function responderCodex(answers: AnswerItem[], displayed: AskQuestionPayload) {
    const a = answers[0];
    if (a?.kind === 'option' && a.indices.length) await handleSelect(a.indices[0] + 1, displayed.interaction_id);
  }
  // Nascimento da sessao kimi: o hook grava o ticket ~1s apos o 1o prompt e o poll da lista traz
  // tracked=true — carrega history e conecta o SSE (que o guard de kimiPreNascimento no connectSSE
  // segurou ate aqui). Chave em PRIMITIVOS: allSessions troca de referencia a cada poll de 5s,
  // entao efeito lendo o objeto re-rodaria em todo poll (ver pairPeersKey).
  // Vale pro Codex pelo MESMO motivo: a thread nasce quando a pessoa responde o seletor, o poll
  // traz tracked=true, e sem isto a conversa so aparecia saindo da sessao e voltando — a tela diz
  // "responda e a conversa aparece aqui", e essa promessa e este efeito que cumpre.
  let estavaSemId = false;
  let historicoAusente = $state(false);
  let recuperadoJsonl: string | null = null;
  $effect(() => {
    const semId = kimiPreNascimento || codexPreThread;
    const nasceu = !semId && (sessionProvider === 'kimi' || sessionProvider === 'codex')
      && sessionTracked === true;
    // A primeira lista pode chegar depois do 404 e já trazer a thread pronta.
    const recuperar = historicoAusente && sessionJsonl && sessionJsonl !== recuperadoJsonl;
    if ((estavaSemId || recuperar) && nasceu) {
      recuperadoJsonl = sessionJsonl;
      historicoAusente = false;
      kimiSemTranscript = false;
      // O SSE pode ter sido recusado enquanto nao havia transcript (/events 404 -> CLOSED); sem
      // limpar, a faixa de "servidor recusou" sobrevive a chegada do transcript.
      sseRecusado = false;
      error = '';
      connectSSE();
      void loadHistory();
    }
    estavaSemId = semId;
  });
  // Badge do provider na NavBar (mobile): so aparece quando NAO e Claude — antes so o Codex tinha
  // rotulo e uma sessao Pi ficava sem badge nenhum, indistinguivel de uma Claude no celular.
  // O TAP continua so do Codex: a sheet de limites de uso e da API do Codex, o Pi nao tem.
  const providerBadge = $derived(
    sessionProvider && sessionProvider !== 'claude' ? providerName(sessionProvider) : null);
  // Espelho do pane (overlays so-TUI: /status, /config, /help, pickers). MANUAL: o usuario abre pelo
  // botao da NavBar ou pela pilula de aviso — NUNCA toma a tela sozinho (auto-takeover assustava +
  // prendia). tuiOverlay = ha um overlay aberto que SO da pra interagir pela TUI (sem opcoes nativas;
  // awaiting_input vira OptionButtons na lista). Serve so pra DESTACAR (pulsar o botao + mostrar a
  // pilula), nao pra abrir.
  // login: sessao parada no welcome/login do Claude Code (sem .jsonl -> chat vazio). Reusa o mesmo
  // affordance do overlay (pulsa o botao do terminal + pill -> abre o espelho), so com texto proprio.
  const needsLogin = $derived(!!stateEvent?.login && currentState !== 'awaiting_input');
  const tuiOverlay = $derived((!!stateEvent?.overlay || needsLogin) && currentState !== 'awaiting_input');
  let mirrorOpen = $state(false);
  // Terminal de VERDADE no celular (xterm sobre o PTY do backend). O espelho continua vivo pro
  // servidor sem `pty` (Windows), onde este abriria morto.
  let xtermOpen = $state(false);
  // Capacidade do SERVIDOR (GET /api/config, `somente_leitura.terminal_panel`). Default true
  // (assume capaz) pra o primeiro toque nao cair no espelho so porque a config ainda nao chegou;
  // falha de rede tambem mantem true e deixa o proprio terminal mostrar o erro real.
  let terminalCapazMobile = $state(true);
  $effect(() => {
    let vivo = true;
    const srv = sessionServer();
    (srv ? getConfigForServer(srv) : getConfig())
      .then((c) => {
        if (!vivo) return;
        terminalCapazMobile = c.somente_leitura.terminal_panel !== false;
        // Sem provedor de LLM com chave, o bloco de pensamento nem pede tradução.
        capacidades.traducaoPensamento = c.somente_leitura.traducao_pensamento !== false;
      })
      .catch(() => {});
    return () => { vivo = false; };
  });

  // Pergunta nativa do Pi (tool `question`). O Pi nao tem o hook de AskUserQuestion do Claude, mas
  // nao precisa: o toolCall cai no transcript com o payload COMPLETO (pergunta, header, opcoes com
  // descricao) no instante da pergunta. Aqui o app sintetiza o MESMO AskQuestionPayload do Claude e
  // abre o sheet/card nativo; o /answer do backend ramifica por provider e dirige o picker do Pi.
  // Pendente = tool_use 'question' sem tool_result com o mesmo id. (2026-08-04)
  // Kimi: mesmo desenho, mas o parser emite tool_name 'AskUserQuestion' com tool_input JA no shape
  // do Claude ({questions: [{question, header, options, multi_select}]}) — o mapeamento abaixo
  // ramifica por provider. (2026-08-11)
  const pendingPiQuestion = $derived.by(() => {
    const toolName = sessionProvider === 'pi' ? 'question'
      : sessionProvider === 'omp' ? 'ask'
      : sessionProvider === 'kimi' ? 'AskUserQuestion' : null;
    if (!toolName) return null;
    // Varredura UNICA: coleciona os resultados e lembra o ultimo tool_use question; pendente =
    // esse ultimo sem resultado. O(n) por evento novo, loop simples (o fold caro que o projeto
    // baniu era o deriveActivity; aqui e so Set+ultimo — se pesar, medir antes de otimizar).
    const answered = new Set<string>();
    let last: ChatEvent | null = null;
    for (const ev of events) {
      if (ev.kind === 'tool_result' && ev.tool_use_id) answered.add(ev.tool_use_id);
      else if (ev.kind === 'tool_use' && ev.tool_name === toolName && ev.tool_use_id) last = ev;
    }
    return last && !answered.has(last.tool_use_id ?? '') ? last : null;
  });

  $effect(() => {
    const q = pendingPiQuestion;
    if (!q) {
      // A resposta aterrissou no transcript (pelo app ou pelo terminal) -> fecha o sheet se foi
      // uma pergunta do Pi/Kimi que o abriu.
      if (askPiId) { askPiId = null; askOpen = false; }
      return;
    }
    if (askOpen || askPiDismissed === q.id) return;
    const args = (q.tool_input ?? {}) as Record<string, unknown>;
    const mapOpts = (opts: unknown) => (Array.isArray(opts) ? opts : []).map((o) => ({
      label: String((o as Record<string, unknown> | null)?.label ?? ''),
      description: String((o as Record<string, unknown> | null)?.description ?? ''),
    })).filter((o) => o.label);
    if (sessionProvider === 'kimi' || sessionProvider === 'omp') {
      // Shape do Claude: lista de perguntas pronta, so falta snake_case -> camelCase. O `ask` do omp
      // tem a mesma lista, mas so a PRIMEIRA pergunta entra: o picker dele mostra uma por vez e o
      // /answer do backend dirige apenas answers[0] — mostrar as outras prometeria o que nao chega.
      const lista = Array.isArray(args.questions) ? args.questions : [];
      const qs = (sessionProvider === 'omp' ? lista.slice(0, 1) : lista).map((item) => {
        const it = item as Record<string, unknown> | null;
        return {
          header: String(it?.header ?? ''),
          question: String(it?.question ?? ''),
          multiSelect: it?.multi_select === true,
          options: mapOpts(it?.options),
        };
      }).filter((item) => item.question && item.options.length);
      if (!qs.length) {
        console.warn(m.chat_kimi_payload(), args);
        return;
      }
      askPayload = { questions: qs };
    } else {
      const options = mapOpts(args.options);
      if (!options.length || !args.question) {
        // Shape inesperado (o Pi mudou o tool?) — sem o warn o sheet simplesmente parava de abrir um
        // dia, calado. O OptionButtons cru segue como saida.
        console.warn(m.chat_pi_payload(), args);
        return;
      }
      askPayload = {
        questions: [{
          header: String(args.header ?? ''),
          question: String(args.question),
          multiSelect: args.multiSelect === true,
          options,
        }],
      };
    }
    askPiId = q.id;
    askOpen = true;
  });

  // Fechar o sheet SEM responder: se era pergunta do Pi, registra a dispensa pra ele nao reabrir
  // sozinho (o OptionButtons cru segue disponivel como saida).
  function closeAsk() {
    if (askPiId) askPiDismissed = askPiId;
    askOpen = false;
  }
  // Pergunta assíncrona do Codex não tem descarte nativo: sem isto ela volta a cada recarga.
  function cancelAsk(displayed: AskQuestionPayload) {
    const id = displayed.request_id;
    const interactionId = displayed.interaction_id;
    const current = () => askPayload?.request_id === id && askPayload?.interaction_id === interactionId
      && askPayload?.questions === displayed.questions;
    if (!displayed.is_async || typeof id !== 'string') { if (current()) closeAsk(); return; }
    if (current()) closeAsk();
    skipQuestion(sessionName, id, interactionId, sessionServer())
      .then((result) => {
        if (!current()) return;
        if (!result.ok) throw new Error(m.native_action_uncertain());
        askPayload = null;
      })
      .catch((err) => {
        if (!current()) return;
        askOpen = true;
        mostrarAviso(err);
      });
  }
  function openMirror() { mirrorOpen = true; }
  // "Voltar ao chat" = SO esconde o espelho. NAO manda Escape -> a TUI fica como esta (nao fecha o
  // painel que o usuario queria ler). Sair do overlay de proposito = tecla Esc na barra do espelho.
  function closeMirror() { mirrorOpen = false; }
  // Painel de verdade no desktop; espelho no celular -- e tambem no desktop quando o SERVIDOR nao tem
  // a capacidade (Windows: `pty` e POSIX-only, o painel abriria morto). NAO reusar isto no onFallback
  // do AskUserQuestion: o fallback existe pra destravar picker, e o painel bloqueia o /answer (Task 3).
  /** `false` quando nada abriu (a voz conta o motivo em vez de dizer que abriu). */
  function abrirTerminalReal(): boolean {
    // Sem pane só há o que os atalhos abriram: painel/terminal com as abas deles, nunca o espelho.
    if (sessionHeadless && !temTerminalDeAtalho && hangarOf(chatServerId).length === 0) return false;
    if (desktop && onOpenTerminalPanel && terminalPanelDisponivel) onOpenTerminalPanel(sessionHeadless);
    else if (!desktop && terminalCapazMobile) xtermOpen = true;
    else if (!sessionHeadless) mirrorOpen = true;
    else return false;
    return true;
  }
  // Terminais dos atalhos "shell" desta sessão (lib/shortcutTerminals.svelte.ts). Sessão sem pane
  // ganha o botão de terminal quando existe pelo menos um.
  const atalhoKey = $derived(`${chatServerId}::${sessionName}`);
  const temTerminalDeAtalho = $derived(shortcutTerminalsOf(atalhoKey).length > 0);
  const botaoTerminal = $derived(!orqSession && (!sessionHeadless || temTerminalDeAtalho || hangarOf(chatServerId).length > 0));
  // Celular: pedido de aba No Hangar (chip, tile, pergunta) ou pergunta de terminal "Na sessão" desta
  // sessão abre o terminal; quem escolhe a aba e consome o pedido é o TerminalMobile. Pedido de
  // terminal que já não existe é descartado. Foco de atalho comum não abre nada: só a pergunta abre.
  $effect(() => {
    if (desktop || xtermOpen) return;
    const id = liveTerminals.panelRequest[chatServerId];
    const focusId = shortcutTerminals.focus[atalhoKey];
    const asking = focusId
      ? (liveTerminals.byServer[chatServerId] ?? []).find((t) => t.id === focusId && t.owner === sessionName && t.alive && t.question)
      : null;
    if (id) {
      if (hangarOf(chatServerId).some((t) => t.id === id) && terminalCapazMobile) abrirTerminalReal();
      else takeHangarTab(chatServerId);
    } else if (asking && terminalCapazMobile) abrirTerminalReal();
  });
  $effect(() => {
    const key = atalhoKey;
    refreshShortcutTerminals(key).catch(() => { /* servidor sem a rota ou fora: sem botão extra */ });
  });
  // Statusline crua -> campos tipados (modelo, contexto, custo, tempo de sessao).
  const status = $derived(parseStatusLine(stateEvent?.status_line ?? null,
    allSessions.find((s) => s.name === sessionName)));

  // Header: breadcrumb desktop (servidor › sessao › branch) e subtítulo mobile (nome do servidor
  // sob o título — com N servidores, sessões homônimas ficavam indistinguíveis no celular).
  const serverLabel = $derived(listServers().find((s) => s.id === chatServerId)?.label ?? '');
  const contaChip = $derived(chipDaConta(allSessions.find((s) => s.name === sessionName)?.conta));
  // Anel da conta na faixa do campo (celular): a janela mais apertada da conta da sessão, como a
  // pílula de cota do topo do nativo (accounts/usage.rs fullest).
  const sessaoAtual = $derived(allSessions.find((s) => s.name === sessionName));
  // Sessão de outra pessoa num par "ver e recado": o servidor dela recusa toda escrita.
  const soLeituraPar = $derived(sessaoAtual?.guest_kind === 'pair');

  // Faixa "Renomear para X?" só na vista celular: o desktop web não ganha recurso novo.
  const renameServer = $derived(desktop || nested || soLeituraPar ? undefined : listServers().find((s) => s.id === chatServerId));
  let renameReturned = $state<RenameSuggestionResult | null>(null);
  let renameHidden = $state(false);
  const rowRenameSuggestion = $derived(sessaoAtual?.rename_suggestion ?? null);
  const rowRenameWeak = $derived(sessaoAtual?.rename_weak === true);
  const renameSuggestion = $derived(renameHidden || !renameServer ? null : (renameReturned?.suggestion || rowRenameSuggestion));
  const renameWeak = $derived(renameReturned ? renameReturned.weak : rowRenameWeak);
  // A linha que mudou depois do pedido é a sugestão mais nova.
  $effect(() => {
    void rowRenameSuggestion;
    void rowRenameWeak;
    renameReturned = null;
  });
  $effect(() => {
    const server = renameServer;
    const row = sessaoAtual;
    if (!server || !row || (row.rename_suggestion && !row.rename_weak)) return;
    const userMessages = events.filter((e) => e.kind === 'user_msg' && !e.id.startsWith('queued-')).length;
    const asked = untrack(() => requestRenameSuggestionOnce(server, row, userMessages));
    if (!asked) return;
    const mine = ++renameLatest;
    asked.then((s) => { if (s && mine === renameLatest) renameReturned = s; });
  });
  // Só a resposta mais recente vale: a do pedido automático não cobre a do "Outra".
  let renameLatest = 0;
  function renameSuggested(s: RenameSuggestionResult) {
    renameLatest++;
    renameReturned = s;
  }
  const contaPior = $derived.by(() => {
    const binding = sessaoAtual?.engine_binding;
    const conta = binding ? `cliproxy-binding:${binding}` : sessaoAtual?.conta;
    const minha = conta ? faixaDeCota(quotaFeed.contas)?.find((c) => c.id === conta) : null;
    return minha ? piorJanela([minha], status?.model ?? null) : null;
  });
  $effect(() => {
    if (desktop) return;
    quotaFeed.retain();
    return () => quotaFeed.release();
  });
  $effect(() => { if (!desktop) quotaFeed.setServidor(chatServerId ?? ''); });

  // Chip de loop no header: dentro do chat não havia NENHUM sinal de loop ativo (só a lista tinha
  // badge). Os campos vêm do sessionsStore (singleton refcounted — zero SSE novo); tap abre o sheet.
  let loopSheetOpen = $state(false);
  // Navegador embutido: UM POR SESSÃO. O estado mora no store navegadorPanel.abertos (chave
  // serverId::nome) porque o App remonta este Chat por key a cada troca de sessão — com $state
  // local, voltar pra uma sessão que tinha navegador aberto o perderia. O view nativo fica VIVO
  // escondido enquanto isso (o agente segue dirigindo via CDP).
  const navKey = $derived(workspaceSessionKey({ serverId: chatServerId, name: sessionName }));
  // O navegador é uma ABA do painel de contexto (DesktopSessionContext) — "abrir" é ir pra aba
  // (abrindo o painel se recolhido); voltar pra Contexto esconde o view sem fechar, e quem fecha
  // de verdade é o × do painel. A sidebar colapsa com a aba ativa (efeito no ctxPanel).
  function alternarNavegador() {
    if (ctxPanel.aba === 'navegador' && !ctxPanel.recolhido) { ctxPanel.aba = 'contexto'; return; }
    marcarNavAberto(navKey);   // a sessão ganha navegador — e a aba nasce na tab bar
    ctxPanel.recolhido = false;
    ctxPanel.aba = 'navegador';
  }
  // Campos de loop vêm do SSE DA PRÓPRIA SESSÃO (stateEvent), não do sessionsStore: reter o
  // store aqui abria 1 stream de lista POR SERVIDOR no celular (com offline = retry eterno) e
  // derrubava a conexão do pocket — regressão real vista no iPhone, revertida.
  const loopChip = $derived(loopBadge(stateEvent?.loop_status, stateEvent?.loop_iter, stateEvent?.loop_max));
  // Comando de background que sobrou com o turno encerrado (o "N shells still running" da TUI). O
  // backend só manda quando é isso que segura a sessão, então não há o que filtrar aqui.
  const shellsVivos = $derived(stateEvent?.shells ?? []);
  const codexCommands = $derived(stateEvent?.codex_commands ?? []);
  const codexBackground = $derived(codexCommands.filter(command => command.background).length);
  const codexCommandsLabel = $derived(codexCommands.length ? codexBackground
    ? m.codex_terminals_count({ n: codexBackground }) : m.codex_commands_count({ n: codexCommands.length }) : undefined);

  // Clique no cartão de um subagente: abre a aba de Atividade JÁ na conversa dele. Objeto novo a
  // cada clique de propósito — é o que faz o painel reabrir quando se clica no mesmo agente depois
  // de ter voltado pra lista.
  let agenteAberto = $state<{ prompt?: string; titulo: string } | null>(null);
  function abrirAgenteNoPainel(prompt: string | undefined, titulo: string) {
    ctxPanel.aba = 'atividade';
    agenteAberto = { prompt, titulo };
  }
  // O pedido morre ao sair da aba. Sem isto ele fica pendurado na prop: trocar pra Contexto desmonta
  // o painel, e voltar pra Atividade o remonta — o efeito lá dentro veria o pedido velho como novo e
  // reabriria aquele agente, desfazendo o `‹` que o usuário já tinha usado pra voltar à lista.
  $effect(() => {
    if (ctxPanel.aba !== 'atividade' && agenteAberto) agenteAberto = null;
  });
  const crumbs = $derived(
    desktop ? { server: serverLabel, session: sessionName, branch: status?.branch, dirty: status?.dirty ?? false } : null
  );

  function action(id: string, title: string, run: () => void): WorkspaceAction {
    const metadata: Record<string, Pick<WorkspaceAction, 'detail' | 'keywords' | 'group'>> = {
      git: {
        detail: m.chat_acao_git_detalhe(),
        keywords: ['git', m.chat_alteracoes(), 'diff', 'branch'],
        group: m.lista_ferramentas(),
      },
      loop: {
        detail: m.chat_acao_loop_detalhe(),
        keywords: ['loop', m.chat_automacao(), m.chat_iteracoes()],
        group: m.lista_ferramentas(),
      },
      pair: {
        detail: m.chat_acao_parear_detalhe(),
        keywords: ['parear', 'pair', 'par', m.sessao_singular(), 'split'],
        group: m.lista_colaboracao(),
      },
      run: {
        detail: m.chat_acao_run_detalhe(),
        keywords: ['executar', 'workflow', 'run'],
        group: m.lista_ferramentas(),
      },
      terminal: {
        detail: currentState === 'dead'
          ? m.chat_acao_terminal_indisponivel()
          : m.chat_acao_terminal_detalhe(),
        keywords: ['terminal', 'espelho', 'tui', 'pane'],
        group: m.lista_ferramentas(),
      },
      navegador: {
        detail: m.chat_acao_navegador_detalhe(),
        keywords: ['navegador', 'browser', 'localhost', 'site'],
        group: m.lista_ferramentas(),
      },
      modo: {
        detail: !modoLivre ? m.modo_so_ociosa()
          : sessionHeadless ? m.modo_abrir_no_terminal_detalhe() : m.modo_continuar_sem_terminal_detalhe(),
        keywords: ['terminal', 'headless', 'tui', m.modo_continuar_sem_terminal()],
        group: m.lista_ferramentas(),
      },
      recarregar: {
        detail: currentState !== 'idle' ? m.modo_so_ociosa() : m.recarregar_sessao_detalhe(),
        keywords: ['recarregar', 'reload', 'mcp', 'hooks', 'reiniciar'],
        group: m.lista_ferramentas(),
      },
    };
    return {
      id,
      title,
      ...metadata[id],
      disabled: (id === 'terminal' && currentState === 'dead') || (id === 'modo' && (!modoLivre || trocandoModo))
        || (id === 'recarregar' && (currentState !== 'idle' || recarregando)),
      run,
    };
  }

  $effect(() => {
    const publish = onWorkspaceActionsChange;
    if (!desktop || !publishWorkspaceActions || !publish) return;
    publish([
      action('git', m.sessao_git(), () => (gitOpen = true)),
      // Orquestrador não tem pane: parear e rodar workflow não têm onde agir.
      ...(orqSession ? [] : [
        action('pair', m.chat_parear_sessao(), () => (pairOpen = true)),
        action('run', m.chat_executar_workflow(), () => (runOpen = true)),
      ]),
      ...(botaoTerminal ? [action('terminal', m.ctx_terminal(), abrirTerminalReal)] : []),
      ...(modoTrocavel ? [action('modo', sessionHeadless ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal(), trocarModo)] : []),
      ...(recarregavel ? [action('recarregar', m.recarregar_sessao(), recarregar)] : []),
      action('navegador', m.ctx_navegador(), alternarNavegador),
      // Atalhos customizados da fileira: mesma ação do botão, acessível por teclado. O detail é
      // o conteúdo — diz exatamente o que o Enter dispara.
      ...customShortcuts.map(({ shortcut: s, key }): WorkspaceAction => ({
        id: `atalho-${key}`,
        title: s.label,
        detail: s.type === 'shell' ? s.command : s.text,
        keywords: ['atalho', 'shortcut', s.label],
        group: m.lista_atalhos(),
        run: () => triggerShortcut(s),
      })),
    ]);
    // Ao trocar a key servidor-aware ou desmontar este Chat, nenhum callback pode sobreviver.
    return () => publish([]);
  });

  // Anuncio de estado pra screen reader: a transicao que pede acao humana (awaiting_input) nao
  // tinha NENHUM sinal nao-visual. role="status" (aria-live polite) num no visualmente escondido.
  let stateAnnounce = $state('');
  let prevAnnounced: State | null = null;
  $effect(() => {
    const s = currentState;
    if (prevAnnounced !== null && s !== prevAnnounced) {
      if (s === 'awaiting_input') stateAnnounce = m.chat_sessao_aguardando_resposta({ n: sessionName });
      else if (s === 'dead') stateAnnounce = m.chat_sessao_encerrada_anuncio({ n: sessionName });
      else stateAnnounce = '';
    }
    prevAnnounced = s;
  });
  // Painel de atividade: tarefas (TaskCreate/Update) + agentes rodando. Fold INCREMENTAL: o handler
  // do SSE dá push evento a evento — deriveActivity(events) como $derived re-varria o histórico
  // INTEIRO a cada mensagem (O(n) por evento em sessão longa).
  const actFolder = createActivityFolder();
  let transcriptActivity = $state(actFolder.snapshot());
  let subagentRuns = $state<SubagentRun[]>([]);
  let subagentsLoaded = $state(false);
  let subagentReadError = $state('');
  let subagentRetry = $state(0);
  const liveSubagentRuns = $derived(subagentRuns.map(run => projectCodexSubagent(run, stateEvent?.codex_subagents)));
  const codexAgentIds = $derived(codexSubagentActivityKey(stateEvent?.codex_subagents));
  const activity = $derived(isCodex ? projectSubagentActivity(transcriptActivity, liveSubagentRuns, undefined, stateEvent?.codex_subagents) : transcriptActivity);
  // No Claude o AgentRun não leva o agentId: sem o mapa, dois agentes de mesmo prompt não casam com nenhum arquivo.
  // Varre a conversa inteira: só quando há agente rodando para casar.
  const agentIds = $derived(isCodex || !activity.agents.some(agent => agent.running) ? new Map<string, string>() : agentIdentities(events));
  const runningAgents = $derived(activity.agents.filter(agent => agent.running && (!isCodex
    ? !(subagentsLoaded && subagentEnded(matchAgentSubagent(subagentRuns, agent, agentIds), agent.waiting, hasAgentIdentity(agent, agentIds)))
    : codexSubagentState(stateEvent?.codex_subagents, agent.agentId, agent.agentPath)?.state === 'running'
      || (subagentsLoaded && matchAgentSubagent(subagentRuns, agent)?.state === 'running'))));
  let activityConversation = $state(0);
  // O shell de fundo conta junto: pro app "o que está rodando aqui" é uma coisa só. O terminal já
  // mostrava ("5 shells still running") e o app não mostrava nada.
  const activityBadge = $derived(activity.inProgress + runningAgents.length + activity.runningShells);

  // Subagentes que existem NO DISCO (`<session-dir>/subagents/agent-*.jsonl`), contados pelo
  // backend. Sem isto o painel só abria quando o transcript trazia a ferramenta `Agent` — e o uso
  // real mudou: skill que forka entra como `Skill`, e agente de FUNDO não entra como ferramenta
  // nenhuma. Medido em 18/08/2026 numa sessão do usuário: 0 `Agent` no transcript, 3 subagentes no
  // disco, e o botão de Atividade nunca aparecia — com os dados prontos numa rota que já existia.
  let subagentesNoDisco = $state(0);
  const hasActivity = $derived(
    activity.tasks.length > 0 || activity.agents.length > 0 || activity.runningShells > 0
    || subagentesNoDisco > 0 || shellsVivos.length > 0 || (!desktop && codexCommands.length > 0),
  );

  // Quando perguntar: enquanto TRABALHA (é quando nasce subagente) e uma vez ao parar, pra pegar o
  // último que terminou junto com o turno. Sessão parada não fica batendo no backend.
  let subagentesEmVoo: { key: string; activity: string; promise: ReturnType<typeof getSubagents> } | null = null;
  let subagentReadSource = '';
  $effect(() => {
    const acompanhar = !isCodex && currentState === 'working';
    const conversation = activityConversation;
    const source = JSON.stringify([sessionName, sessionServer()?.id, conversation]);
    const nativeIds = isCodex ? codexAgentIds : '';
    const attempt = subagentRetry;
    if (source !== subagentReadSource) {
      subagentReadSource = source; subagentsLoaded = false; subagentRuns = []; subagentesNoDisco = 0; subagentReadError = '';
    }
    let vivo = true;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    async function contar() {
      try {
        const key = JSON.stringify([source, attempt]);
        if (!subagentesEmVoo || subagentesEmVoo.key !== key) {
          const request = { key, activity: nativeIds, promise: getSubagents(sessionName, sessionServer()) };
          request.promise = request.promise.finally(() => { if (subagentesEmVoo === request) subagentesEmVoo = null; });
          subagentesEmVoo = request;
        }
        const request = subagentesEmVoo;
        const lista = await request.promise;
        if (vivo && conversation === activityConversation) {
          subagentesNoDisco = lista.length; subagentRuns = lista; subagentsLoaded = true; subagentReadError = '';
          if (request.activity !== nativeIds) subagentRetry += 1;
        }
      } catch {
        if (!vivo) return;
        subagentReadError = m.atividade_erro_subagentes();
        if (isCodex) retryTimer = setTimeout(() => void contar(), 5000);
      }
    }
    // A 1ª contagem espera a conversa pintar (ver lib/aquecimento): ela só acende o ponto do botão
    // de Atividade. Depois que o histórico chega a espera já está resolvida e o ciclo de 5s corre
    // no ritmo de sempre.
    let id: ReturnType<typeof setInterval> | undefined;
    void aoAquecer(sessionName, aquecimento.signal).then((liberado) => {
      if (!vivo || liberado === false) return;
      void contar();
      if (acompanhar) id = setInterval(contar, 5000);
    });
    return () => { vivo = false; clearTimeout(retryTimer); if (id !== undefined) clearInterval(id); };
  });

  // Workflow roda em BACKGROUND -> nao da pra inferir "rodando" so pelos eventos (activity.ts marca
  // workflow running:false). Pergunta ao backend (le os arquivos do run) SÓ com motivo: sheet de
  // atividade aberto ou run ainda ativo; um workflow NOVO no transcript (wfCount muda) dispara UM
  // poll (kick) que, se estiver rodando, liga o loop de 4s até terminar. Antes: qualquer workflow
  // no histórico (mesmo finalizado há dias) pollava a cada 4s pra sempre.
  let workflowRunning = $state(false);
  let workflowsEmVoo: ReturnType<typeof getWorkflows> | null = null;
  const wfCount = $derived(activity.agents.filter((a) => a.kind === 'workflow').length);
  const activityRunning = $derived(workflowRunning || runningAgents.length > 0);
  $effect(() => {
    if (!wfCount) { workflowRunning = false; return; }
    const sustain = activityOpen || workflowRunning;
    let alive = true;
    async function poll() {
      try {
        const ws = await (workflowsEmVoo ??= getWorkflows(sessionName, sessionServer())
          .finally(() => { workflowsEmVoo = null; }));
        if (alive) workflowRunning = ws.some((w) => w.running);
      } catch { /* offline / sem run -> ignora */ }
    }
    poll(); // kick: roda 1x a cada mudança de wfCount/activityOpen/workflowRunning
    const id = sustain ? setInterval(poll, 4000) : undefined;
    return () => { alive = false; if (id !== undefined) clearInterval(id); };
  });

  // Contadores/folds incrementais re-semeados junto com `events` (reseed completo).
  function reseedDerived() {
    actFolder.reset(events);
    transcriptActivity = actFolder.snapshot();
    asstCount = countAssts(events);
    // Reseed NÃO é "commitou bloco novo": trocar o conjunto de eventos (history em dois tempos,
    // /clear, resume) mexe no contador sem nenhum turno ter fechado. Sem sincronizar aqui, abrir a
    // conversa no meio de um turno longo MATAVA a prévia — ela chega antes do /history (o SSE
    // manda o texto do pane na hora da inscrição, o history é fetch), o reseed disparava o
    // "committed" do effect abaixo, e o broker só reemite em MUDANÇA do pane: num painel de
    // tarefas parado, nunca mais. Quem de fato detecta commit é o handler do SSE, que já zera o
    // preview no mesmo flush do append (swap atômico).
    _asstSeen = asstCount;
  }

  // Classifica o erro de carga: 404 / "not found" = transcript trocado ou backend reiniciou (o caso
  // mais comum) -> copy propria + saida. O resto mostra a mensagem crua.
  const errorInfo = $derived({ notFound: /(^|\D)404(\D|$)/.test(error) || /not found/i.test(error) });

  // Carga em DOIS TEMPOS. O /history sem limite lê o jsonl inteiro (medido: 1596 eventos, ~542ms
  // num transcript de 136MB) só pro MessageList montar as últimas 120 linhas — e pagava isso ao
  // ABRIR a conversa e a cada volta do segundo plano (no iPhone, o tempo todo). Agora a cauda vem
  // primeiro (a tela pinta com ela) e o histórico antigo chega em segundo plano, de modo que rolar
  // pra cima continua revelando páginas EM MEMÓRIA, sem chamada nova ao backend (invariante do
  // CLAUDE.md).
  // 400 e não 120: (a) o MessageList janela em WINDOW=120 eventos CRUS e filtra tool_result, então
  // 120 crus podem virar meia dúzia de bolhas numa sessão de ferramentas; 400 dão ~2 páginas de
  // PAGE=100 pra rolar antes de a carga de fundo chegar; (b) 400 > _BACKFILL_LINES=200 do SSE, o
  // que faz a mesma cauda servir pra fechar o buraco do resume (onVisible) sem re-baixar tudo.
  const TAIL_FIRST = 400;
  // Uma geração por carga: troca de sessão, /clear, resume ou destroy invalidam o que está em voo,
  // pra resposta velha nunca cair na sessão errada (padrão que já existia como `visGen`).
  let histGen = 0;
  // ...e a geração nova ABORTA o fetch da anterior. O guard de geração já descartava a resposta
  // velha, mas o download seguia até o fim: pular de sessão em sessão no switcher (cada uma é um
  // Chat NOVO por {#key}), abrir o PairChatModal/split (outro Chat, outra carga de fundo) ou dar
  // /clear no meio deixava vários /history completos disputando a rede — no celular, justamente o
  // caso que a carga em dois tempos existe pra resolver.
  let histAbort: AbortController | null = null;
  let cacheDaCarga: Set<ChatEvent> | null = null;
  function newHistLoad(): AbortSignal {
    histGen++;
    histAbort?.abort();
    histAbort = new AbortController();
    return histAbort.signal;
  }
  // A carga de FUNDO não completou. 'failed' = erro de rede/backend, e tocar tenta de novo.
  // 'unjoinable' = o histórico veio de OUTRO transcript (nenhum id em comum, /clear no meio do
  // voo): a conversa fica truncada na cauda e o usuário precisa saber — mas repetir a busca daria
  // o mesmo resultado, então esta não convida a tentar. Sumir calada é que não pode.
  let histGap = $state<'' | 'failed' | 'unjoinable'>('');

  // Primeira carga: teto CURTO e uma segunda tentativa. Medido no iPhone em 17/08/2026 — abrir uma
  // sessao caia num skeleton parado por minutos e o pedido NAO aparecia no log do backend (nem
  // chegou a sair do celular). Com o teto unico de 45s, esse tempo todo era tela de esqueleto sem
  // nada pra fazer. Agora: 10s, segunda tentativa (conexao nova) com 15s, e ai a tela de erro com o
  // botao de tentar de novo — que ja existia e ninguem alcancava.
  const TAIL_TIMEOUT_1 = 10_000;
  const TAIL_TIMEOUT_2 = 15_000;
  let histRetentando = $state(false);

  // `g` (a geracao da carga) entra aqui pelo mesmo motivo de todo o resto do loadHistory: uma carga
  // velha nao pode escrever na tela da carga nova. Sem isso, o aviso ficava aceso pela ordem em que
  // os `finally` calham de rodar — que hoje funciona e nao e garantia de nada.
  async function tailComRetentativa(signal: AbortSignal, g: number, etag: string | null) {
    try {
      return await getHistoryDesde(sessionName, TAIL_FIRST, etag, signal, TAIL_TIMEOUT_1, sessionServer());
    } catch (err) {
      // So o TETO justifica repetir. Cancelamento (troca de sessao, /clear) e erro do servidor
      // (404/500) sobem: repetir os dois seria pedir de novo o que ja falhou de verdade.
      if (!isTimeoutError(err)) throw err;
      if (g === histGen) histRetentando = true;
      try {
        return await getHistoryDesde(sessionName, TAIL_FIRST, etag, signal, TAIL_TIMEOUT_2, sessionServer());
      } finally {
        if (g === histGen) histRetentando = false;
      }
    }
  }

  // Pinta a cauda guardada, se houver uma sob a chave desta sessão. Devolve se pintou.
  function pintarDoCache(): boolean {
    const cache = lerCaudaChat(servidorDaCauda, sessionJsonl);
    if (!cache?.eventos.length) return false;
    events = cache.eventos;
    for (const event of events) cacheDaCarga?.add(event);
    etagCauda = cache.etag;
    rebuildIndex();
    reseedDerived();
    ancora++;
    loading = false;
    return true;
  }

  // A chave da cauda é o `jsonl`, e ele vem da LISTA de sessões, que é um REST à parte disparado no
  // onMount — ou seja, chega DEPOIS da primeira carga. Sem esta segunda chance a chave era sempre
  // nula na abertura: a cauda era gravada no onDestroy e nunca lida, e toda entrada pagava a espera
  // da rede que o cache existe pra evitar. Só pinta enquanto a rede não respondeu (tela ainda
  // vazia); chegando depois disso, quem manda é a resposta do servidor.
  $effect(() => {
    if (!sessionJsonl || !cacheDaCarga || !loading || events.length) return;
    pintarDoCache();
  });

  async function loadHistory(useCache = true) {
    const signal = newHistLoad();
    const g = histGen;
    histGap = '';
    histRetentando = false;   // carga nova comeca sem o aviso da anterior, igual ao histGap
    // Carga nova = geração nova: a busca de antigos da anterior foi abortada junto, e deixar a
    // trava levantada faria a primeira rolagem até o topo desta ser engolida em silêncio.
    buscandoAntigos = false;
    // A cauda da última visita pinta a tela ANTES de qualquer rede. Sem isto, voltar pra uma sessão
    // dez segundos depois pagava a espera inteira de novo, porque a rota #/chat desmonta o Chat no
    // celular e leva `events` junto. Pintar cedo já existiu e foi revertido (b9db4367) porque a
    // janela da MessageList não re-ancorava numa carga que chegasse com a lista montada — quem
    // conserta isso é a `ancora`, e ela sobe aqui e a cada resposta do servidor.
    const registroCache = useCache ? new Set<ChatEvent>() : null;
    cacheDaCarga = registroCache;
    const pintouDoCache = useCache && pintarDoCache();
    try {
      const r = await tailComRetentativa(signal, g, pintouDoCache ? etagCauda : null);
      if (g !== histGen) return;   // outra carga assumiu no meio do voo: esta resposta é velha
      if (r === 'igual') {
        // Nada mudou no servidor desde a cauda que está na tela: ela CONTINUA sendo a verdade, e
        // não há corpo pra aplicar. É este o caminho que faz entrar numa sessão sem novidade custar
        // ~200 bytes em vez de 313 KB.
        temMaisNoServidor = events.length >= TAIL_FIRST;
      } else {
        // O SSE abre antes desta carga: a costura preserva prefixo antigo, sufixo novo e fila local.
        events = mergeAposentando(r.eventos, {
          preserveNoSeam: !registroCache?.size,
          removedIds: retiredQueuedIds,
          cachedEvents: registroCache ?? undefined,
        });
        etagCauda = r.etag;
        rebuildIndex();
        reseedDerived();
        ancora++;
        // A fase 2 NÃO dispara mais aqui. Ela custava 1,2 MB por ENTRADA numa sessão grande (medido
        // em 06/09/2026 na `pr-junior`, transcript de 31,9 MB) e servia a UMA coisa só: estar
        // pronta caso a pessoa rolasse pra cima. Quem entra pra ler as últimas mensagens e sair — o
        // uso normal no celular — pagava por um histórico que nunca olhou. Agora quem pede é a
        // MessageList, quando a rolagem chega ao topo do que existe em memória (`onFimDoLocal`).
        // Veio menos que o pedido = o transcript inteiro coube na cauda; nem há o que buscar.
        temMaisNoServidor = r.eventos.length >= TAIL_FIRST;
      }
      error = '';
      kimiSemTranscript = false;   // transcript existe -> sai do modo "kimi pre-1o-prompt"
      historicoAusente = false;
    } catch (err) {
      if (isAbortError(err) || g !== histGen) return;   // cancelado ≠ falhou: nada na tela
      historicoAusente = (err as { status?: number } | null)?.status === 404;
      // Teto estourado vira frase traduzida: o texto que o navegador poe no TimeoutError e
      // "signal timed out", que nao diz nada pra quem le a tela (mesma troca que o
      // apiFetchForServer ja faz em lib/api.ts).
      const msg = isTimeoutError(err) ? m.chat_historico_sem_resposta()
        : err instanceof Error ? err.message : m.chat_erro_carregar_historico();
      // Kimi pre-1o-prompt e Codex pre-thread: o 404 do /history e ESPERADO (o transcript so nasce
      // no 1o turno) -> nao vira a tela de erro "Não encontrei o transcript", que apavorava num
      // estado que e por design. Pelo `.status` que o apiFetch anexa, NAO por regex na frase do
      // backend: o texto do detail e prosa (traduzir/reescrever ele apagaria esta tela sem quebrar
      // teste nenhum). Mesmo padrao do 409 do terminal, linha ~1324, e do Composer.
      // Limpar `events` faz parte da resposta: "não há transcript" significa que o que está na tela
      // veio do cache e não é desta sessão. O caminho normal só substitui a pintura quando o
      // servidor responde com uma cauda — aqui ele nunca responde, e ela ficaria.
      if ((err as { status?: number } | null)?.status === 404
          && (sessionProvider === 'kimi' || sessionProvider === 'codex')) {
        events = [];
        etagCauda = null;
        rebuildIndex();
        reseedDerived();
        kimiSemTranscript = sessionProvider === 'kimi';
        return;
      }
      if (events.length) {
        error = '';
        histGap = 'failed';
      } else {
        error = msg;
      }
    } finally {
      if (cacheDaCarga === registroCache) cacheDaCarga = null;
      if (g === histGen) loading = false;
      // Conversa na tela (ou desistimos dela): o trabalho especulativo pode correr. Vale também no
      // ramo de ERRO — histórico que falhou não é motivo pra a pílula de modelo ficar sem catálogo.
      // Sem o `if`: uma carga abortada é sempre sucedida por outra, que solta na vez dela.
      if (g === histGen) soltarAquecimento(sessaoDoPortao);
    }
  }

  // A cauda veio cheia, então existe histórico anterior a ela no servidor. Vira falso quando a
  // fase 2 já trouxe tudo — sem isso, cada rolagem até o topo repetiria a busca do arquivo inteiro.
  let temMaisNoServidor = false;
  let buscandoAntigos = false;
  let cargaAntigos: Promise<void> | null = null;

  // Chamado pela MessageList quando a rolagem chega ao topo do que há em memória.
  function pedirMaisAntigos() {
    if (!temMaisNoServidor) return;
    loadOlderInBackground(histGen);
  }

  // Rolagem e abertura de citação compartilham a mesma carga, cancelada com a geração do chat.
  function loadOlderInBackground(g: number) {
    // A trava mora AQUI, não em quem chama: os outros dois caminhos — a pílula de "tentar de novo"
    // e a retomada do segundo plano — chamam esta função direto, e dois toques rápidos na pílula
    // (que não desabilita durante a busca) disparavam dois downloads do arquivo inteiro.
    if (buscandoAntigos) return cargaAntigos;
    buscandoAntigos = true;
    cargaAntigos = getHistory(sessionName, undefined, histAbort?.signal, undefined, sessionServer())
      .then((full) => {
        if (g !== histGen || !alive) return;   // resposta velha/pós-destroy: NÃO aplica
        if (!hasSeam(full, events)) {
          histGap = 'unjoinable';
          return;
        }
        events = mergeAposentando(full, { removedIds: retiredQueuedIds });
        rebuildIndex();
        reseedDerived();
        histGap = '';
      })
      .catch((err) => {
        if (isAbortError(err) || g !== histGen || !alive) return;   // cancelado ≠ falhou
        histGap = 'failed';
      })
      .finally(() => {
        if (g !== histGen) return;
        // Trouxe (ou tentou trazer) o arquivo INTEIRO: não há segunda página. Solta as duas travas
        // — a de "está buscando" e a de "existe mais lá" —, senão a próxima rolagem até o topo
        // repetiria o download completo. Falha some daqui de propósito: quem avisa é o `histGap`,
        // e o toque nele é que tenta de novo.
        buscandoAntigos = false;
        cargaAntigos = null;
        temMaisNoServidor = false;
      });
    return cargaAntigos;
  }

  // Watchdog de liveness: o backend manda um evento 'ping' a cada 10s. 25s sem NADA (msg/state/ping)
  // = conexao morta sem aviso (half-open: mobile trocou de rede / app no background / backend caiu).
  // Backoff do reconnect por erro (3s -> 30s). Auditoria: sem isto, com a VPN caida, o retry
  // nativo do EventSource + o setTimeout de 3s martelavam ~2 conexoes a cada 3s pra sempre.
  const SSE_RETRY_MIN = 3000;
  // Prazo para o `queue` do retrato chegar depois do primeiro quadro da conexão.
  const QUEUE_SNAPSHOT_MS = 3000;
  const SSE_RETRY_MAX = 30000;
  let sseRetryDelay = SSE_RETRY_MIN;
  // CLOSED seguidos com a sessao viva na lista: o teto que impede o laco que a faixa existe pra cortar.
  const SSE_RECUSAS_MAX = 3;
  let sseRecusasSeguidas = 0;
  // Servidor recusou o stream de vez (readyState CLOSED no onerror). Mostra a faixa com
  // "tentar de novo" em vez de reconectar em laço.
  let sseRecusado = $state(false);
  // O stream caiu desde a última conexão boa: a próxima, ao abrir, ressincroniza a cauda.
  let cairaAntes = false;
  // Componente vivo? connectSSE pos-destroy criava EventSource FANTASMA (watchdog proprio,
  // reconectando pra sempre, nada nunca fecha) — 1 leak por ciclo background->foreground->navegar.
  let alive = false;

  function connectSSE() {
    if (!alive) return;
    // Kimi pre-1o-prompt: /events 404 (sem jsonl) -> nao conecta ate o flip tracked (efeito mais
    // abaixo dispara). Sem este guard o onerror virava retry com backoff martelando pra sempre um
    // endpoint que so passa a existir depois do primeiro envio.
    // Codex junto: sem thread o /events 404a igual, e o EventSource fecha em CLOSED — a faixa
    // "o servidor recusou" aparecia sobre uma sessao que so ainda nao comecou.
    if (kimiPreNascimento || codexPreThread) return;
    // Servidor que saiu da lista: não há para onde abrir o stream.
    if (sessionServer()?.removed) { sseRecusado = true; return; }
    const destino = sessionServer()?.baseUrl ?? getBaseUrl();
    const inicio = Date.now();
    const req = diag.novoReq();
    let primeiroQuadro = true;
    let queueSeen = false;
    const quadroFalhou = (codigo: string) => diag.registrar({ evento: 'sse.quadro_falhou',
      nivel: 'erro', tela: 'chat', sessao: sessionName, req, codigo }, destino);
    // O callback mantém o destino da conexão mesmo se o usuário trocar de servidor.
    function armWatchdog() {
      clearTimeout(watchdog);
      // Primeiro quadro com prazo curto: na volta do iOS o pedido às vezes fica preso na rede e
      // uma nova tentativa passa antes de a pessoa desistir e reabrir o app. Mesmo prazo da lista.
      const ms = primeiroQuadro ? 10_000 : 25_000;
      watchdog = setTimeout(() => {
        diag.registrar({ evento: 'sse.mudo', nivel: 'aviso', tela: 'chat', sessao: sessionName,
          req, ms, codigo: primeiroQuadro ? 'primeiro_quadro_timeout' : undefined }, destino);
        if (currentState === 'dead') return;
        cairaAntes = true;   // conexão muda também é buraco
        if (primeiroQuadro) {
          // Com backoff: servidor lento pra responder viraria um laço de reabertura a cada 10s.
          es?.close(); es = null;
          reagendarSSE();
          return;
        }
        reabertoPeloWatchdogEm = Date.now();
        connectSSE();
      }, ms);
    }
    function noteAlive() {
      if (primeiroQuadro) {
        primeiroQuadro = false;
        // O retrato chega junto do primeiro quadro: sem `queue` nele, o painel volta a sair das bolhas.
        clearTimeout(queueAbsentTimer);
        queueAbsentTimer = setTimeout(() => { if (!queueSeen) serverQueue = null; }, QUEUE_SNAPSHOT_MS);
        diag.registrar({ evento: 'sse.conectou', tela: 'chat', sessao: sessionName,
          req, ms: Date.now() - inicio }, destino);
        if (cairaAntes) {
          // A queda pode ter sido longa: o stream novo não reemite nota local antiga (ela vem só
          // pelo /history, no lugar do relógio), então o buraco é fechado pela cauda.
          cairaAntes = false;
          void ressincronizarCauda();
        }
      }
      sseRetryDelay = SSE_RETRY_MIN;
      sseRecusasSeguidas = 0;
      armWatchdog();
    }
    clearTimeout(reconnectTimer);
    if (es) { es.close(); es = null; }
    sseRecusado = false;

    es = openEventStream(sessionName, lastEventId, req, sessionServer());
    // Ciclo de vida da conexão no diário de uso. É o que faltava nos relatos de "a conversa parou"
    // e "as sessões sumiram": sem isto não dá pra distinguir queda de rede, reconexão em laço e
    // conexão viva com a lista congelada, e a análise vira chute.
    diag.registrar({ evento: 'sse.abrir', tela: 'chat', sessao: sessionName,
                     provider: sessionProvider, req }, destino);
    armWatchdog();

    const onMessage = (e: { data: string; lastEventId?: string }) => {
      noteAlive();
      if (loading) loading = false;
      // Chegou conversa: o aviso de "não carregou o histórico" não pode continuar na frente dela.
      // A tela de erro SUBSTITUI a lista inteira ({:else if error}), então um erro aceso por uma
      // carga que falhou ficava preso mesmo depois de o SSE se recuperar sozinho e voltar a
      // entregar mensagens — o mesmo sintoma que este trabalho veio consertar, entrando por outra
      // porta. Quem apagava o aviso era só o toque em "tentar de novo".
      if (error) error = '';
      // Guarda a posição de retomada. Só o transcript carrega id ("<stem>:<offset>"); state/preview/
      // ping vêm sem, de propósito — o último id visto tem que ser sempre o do transcript, senão a
      // retomada apontaria pro lugar errado e pularia mensagens.
      if (e.lastEventId) lastEventId = e.lastEventId;
      try {
        const ev = JSON.parse(e.data) as ChatEvent;
        if (retiredQueuedIds.has(ev.id)) return;
        if (ev.queued_confirmed && ev.id.startsWith('queued-')) {
          retiredQueuedIds.add(ev.id);
          events = events.filter((x) => x.id !== ev.id);
          rebuildIndex();
          return;
        }
        // Dedup cruzado fila<->transcript: a fila duravel emite user_msg sintetico (id "queued-").
        // Quando o Claude Code grava o prompt real, chega o user_msg real -> tira o sintetico de
        // mesmo texto (por linha, pq ele pode fundir varias). E nao adiciona sintetico se o real
        // ja existe. (covers: a "cobre" b se forem iguais, b for linha de a, ou b for prefixo
        // de linha de a — o eco com sufixo, ver lib/covers.ts.)
        if (ev.kind === 'user_msg' && ev.text) {
          // Textos das bolhas da fila que ja estao na tela — as candidatas a dona de uma linha do
          // transcript. Cobrir nao basta: quem sai da tela e a DONA (ver lib/covers.ts).
          const filas: { i: number; text: string }[] = [];
          for (let i = 0; i < events.length; i++) {
            const x = events[i];
            if (x.kind === 'user_msg' && x.id.startsWith('queued-') && x.text) filas.push({ i, text: x.text });
          }
          if (ev.id.startsWith('queued-')) {
            // Dedup INTEGRAL (todos os events): o follow re-emite a fila INTEIRA a cada reconexao;
            // limitar a janela (tentado em 2026-07-02) deixava entradas antigas escaparem e
            // aparecerem soltas no fim do chat. O falso-positivo raro (um "ok" antigo engolindo a
            // bubble de um "ok" novo na fila) e o custo aceito — cosmetico e a entrega nao muda.
            // O sintetico so e engolido se ELE for o dono da linha real: se outra bolha da fila a
            // reivindica de forma mais especifica, a linha e dela e esta aqui continua pendente
            // (senao o aviso "não chegou" da mais curta sumia pela linha da mais longa).
            const candidatos = [...filas.map((f) => f.text), ev.text];
            if (events.some((x) => x.kind === 'user_msg' && !x.id.startsWith('queued-') && x.text
                  && especificidade(x.text, ev.text!) >= 0
                  && donoDaLinha(x.text, candidatos) === candidatos.length - 1)) {
              return; // real ja cobre este texto, e ele e o dono -> ignora o sintetico
            }
          } else {
            // Remove SO a bolha DONA desta linha (nao todas, e nao a 1a que casar): com duas "ok"
            // na fila e uma real commitada, a 2a continua pendente e visivel.
            const dono = donoDaLinha(ev.text, filas.map((f) => f.text));
            if (dono >= 0) {
              const qi = filas[dono].i;
              retiredQueuedIds.add(events[qi].id);
              events = [...events.slice(0, qi), ...events.slice(qi + 1)];
              rebuildIndex();
            }
          }
        }
        // Dedupe by id: the SSE replays the whole transcript on every (re)connect and
        // loadHistory() also seeds events — without this, messages double up and the
        // keyed {#each} chokes on duplicate ids.
        const i = idIndex.get(ev.id);
        if (i !== undefined) {
          const next = events.slice();
          next[i] = ev;
          events = next;
        } else if (ev.id.startsWith('queued-') && typeof ev.queued_ts === 'number'
                   && posicaoPeloRelogio(ev.queued_ts) < events.length) {
          // Reconexão do SSE reemite a fila inteira (o `seen` do follow zera), inclusive uma
          // entrada desistida de horas atrás. Anexada no fim, ela "aparecia agora" entre mensagens
          // recentes — parecia mensagem nova que ninguém mandou. Entra no lugar do relógio dela
          // (`queued_ts`; o `ts` de exibição da bolha da fila é null de propósito), como o
          // histórico já faz no reload.
          const pos = posicaoPeloRelogio(ev.queued_ts);
          events = [...events.slice(0, pos), ev, ...events.slice(pos)];
          rebuildIndex();
        } else {
          idIndex.set(ev.id, events.length);
          events = [...events, ev];
          // Folds incrementais: evento NOVO alimenta o painel de atividade e o contador de
          // assistant_msg (replaces do replay não passam aqui -> não contam dobrado).
          if (ev.kind === 'thinking' && pensamentoVivo) limparPensamento();
          if (ev.kind === 'tool_use' && ferramentaViva) limparFerramenta();
          // Fala do pai, mensagem do usuário e avisos de interrupção também entram: encerram o
          // subagente em primeiro plano cujo tool_result o harness não gravou.
          if (ev.kind !== 'notice' || ev.text === 'interrupted' || ev.text === 'turn_aborted') {
            actFolder.push(ev);
            transcriptActivity = actFolder.snapshot();
          }
          if (ev.kind === 'assistant_msg' && ev.text) {
            asstCount += 1;
            // Swap preview->bolha ATOMICO: o bloco real entra SEM animacao (swapIds) e o preview
            // zera AQUI, sincrono, no mesmo flush do append -> UM paint so, sem frame vazio nem
            // texto duplicado. A bolha nasce no mesmo y do preview: o que ja foi lido nao se move.
            // (Antes: append num flush + limpeza do preview num $effect pos-render = 2 repaints,
            // bolha re-animando e scroll pulando — o usuario perdia o ponto da leitura.)
            if (previewText) {
              swapIds.add(ev.id);
              cancelPreviewDrop();
              previewText = '';
            }
          } else if (recordsPreview(ev, previewText)) {
            swapIds.add(ev.id);
            cancelPreviewDrop();
            previewText = '';
          }
        }
      } catch { quadroFalhou('message'); }
    };
    es.addEventListener('message', onMessage);
    es.addEventListener('queue_confirmed', onMessage);

    es.addEventListener('state', (e) => {
      noteAlive();
      try {
        stateEvent = JSON.parse(e.data) as StateEvent;
        // Turno acabou sem bloco de assistente (só ferramentas, ou interrompido): ninguém mais viria
        // apagar a prévia, porque o "" deixou de apagá-la enquanto working (ver o handler de
        // preview). Sair de `working` é o outro dono — mas via CARÊNCIA (dropPreviewSoon), nunca
        // na hora: o assistant_msg do .jsonl chega DEPOIS deste evento, e zerar aqui era o pisca
        // (prévia some -> buraco -> bolha volta re-animando).
        if (stateEvent?.state === 'working') cancelPreviewDrop();
        else if (previewText) dropPreviewSoon();
        // Pergunta respondida em OUTRO aparelho (ou direto no terminal): o pane sai do
        // `awaiting_input` e ninguem mais fechava o stepper AQUI — ele ficava na tela pedindo
        // resposta de algo ja respondido. Pergunta de Pi/Kimi tem dono proprio (o $effect do
        // `pendingPiQuestion`, que fecha pelo tool_result) e o estado do pane dela nao segue essa
        // regra -> so o caso do Claude, que abre pelo evento SSE.
        if (askOpen && !askPiId && askPayload?.interaction_id == null && askPayload?.provider !== 'codex' && stateEvent?.state !== 'awaiting_input') askOpen = false;
      } catch (err) {
        quadroFalhou('state');
        // Mesmo motivo do handler de `preview` logo abaixo: engolir aqui congela a prévia na tela
        // (este handler virou o OUTRO dono dela) e ainda deixa o `stateEvent` preso no valor
        // antigo. O erro não pode derrubar o SSE, mas tem que dar pra ver no dev.
        if (import.meta.env.DEV) console.debug('state: evento ilegivel', err);
      }
    });

    // Faixa de estatísticas da sessão (app/stats.py). Full-replace; ausência de evento = sem faixa.
    es.addEventListener('stats', (e) => {
      try { statsEvent = JSON.parse(e.data) as StatsEvent; } catch { quadroFalhou('stats'); }
    });

    // Fila do Hangar (Claude e Codex): lista inteira e ordem a cada mudança, de qualquer aparelho.
    es.addEventListener('queue', (e) => {
      noteAlive();
      queueSeen = true;
      try {
        const data = JSON.parse(e.data);
        serverQueue = parseQueuePanel(data);
        // Apagadas noutro aparelho: a bolha delas sai daqui também.
        const gone = queueRemovedBubbleIds(data);
        for (const id of gone) retiredQueuedIds.add(id);
        dropQueuedBubbles(gone);
      } catch { quadroFalhou('queue'); }
    });

    // Heartbeat do backend: so prova de vida (reseta o watchdog numa conexao ociosa, sem msgs).
    es.addEventListener('ping', () => noteAlive());

    // Stepper nativo AskUserQuestion: abre o sheet com as perguntas recebidas via SSE
    es.addEventListener('ask_question', (e) => {
      try {
        const next = JSON.parse(e.data) as AskQuestionPayload | null;
        if (!next) { askPayload = null; askOpen = false; return; }
        // O retrato de reconexão não pode apagar escolhas nem reabrir uma pergunta dispensada.
        if (askPayload && next.interaction_id === askPayload.interaction_id
            && next.request_id === askPayload.request_id
            && (next.interaction_id != null || (next.provider === 'codex' && askPayload.provider === 'codex'))) return;
        askPayload = next;
        askOpen = true;
      } catch { quadroFalhou('ask_question'); }
    });

    // O agente abriu/empurrou o navegador embutido desta sessão (POST /api/sessions/<nome>/nav,
    // via `hangar-preview open`). Marca no store SEMPRE (sem guard de desktop: se ele chegar com o
    // usuário no celular e for descartado, o navegador nunca abre — marcado, abre quando a sessão
    // estiver num desktop). O NavegadorPane monta pelo navOpen derivado e abre com a url salva.
    es.addEventListener('nav', (e) => {
      try {
        const { url } = JSON.parse(e.data) as { url?: string };
        marcarNavAberto(navKey);
        if (url) atualizarNavUrl(navKey, url);
        // o agente abriu -> a aba Navegador já aparece aberta (e o painel, se estava recolhido)
        ctxPanel.recolhido = false;
        ctxPanel.aba = 'navegador';
      } catch (err) {
        quadroFalhou('nav');
        // Mesmo motivo dos handlers ao lado: engolir calado esconderia um evento 'nav' malformado.
        if (import.meta.env.DEV) console.debug('nav: evento ilegivel', err);
      }
    });

    // Preview ao vivo (best-effort) do bloco de assistente em voo. Full-replace; tambem e prova de
    // vida (mas NAO a unica — entre turnos nao ha preview, por isso o ping ancora o watchdog).
    es.addEventListener('preview', (e) => {
      noteAlive();
      try {
        const ev = JSON.parse(e.data) as { text?: string; md?: boolean; full?: boolean; vivo?: boolean };
        const t = ev.text ?? '';
        // Guard de monotonicidade: frame TRANSITORIO do pane (mid-redraw) as vezes chega como
        // PREFIXO do texto ja mostrado -> ignorar, senao o texto recua e re-cresce (stuttering).
        // Vazio (drop) e conteudo realmente novo passam.
        // O guard so vale DENTRO da mesma fonte. Quando `md` ou `full` vira (a extensao do agente
        // caiu no meio do turno e a previa voltou pro pane, ou a costura recomecou e o frame de
        // troca veio com full=False), o texto novo costuma ser MENOR e prefixo do anterior — e
        // descartar esse evento congelaria a bolha numa fonte que ja nao existe, sem nenhum sinal.
        // Troca de fonte passa sempre.
        if (t && !!ev.md === previewMd && !!ev.full === previewFull
            && t.length < previewText.length && previewText.startsWith(t)) return;
        // VAZIO enquanto a sessão TRABALHA não apaga a bolha. Medido em 11/08/2026, 200ms de
        // amostragem numa sessão Claude: entre uma ferramenta e outra o extrator não acha prosa
        // no pane e manda "", a bolha desmontava, e cada ciclo tirava e repunha ~53px (o maior,
        // 139px) da altura da lista — 7 ciclos em 18s. Como a conversa fica ancorada no fim, tudo
        // o que estava sendo lido subia e descia junto: o "pulo".
        // Não vira bolha fantasma porque quem apaga a prévia de verdade são os DOIS donos que já
        // existem: o `assistant_msg` real (swap atômico, ~30 linhas acima) e a saída de `working`
        // (logo abaixo, no handler de state). O "" só perdeu o papel de terceiro dono.
        if (!t) {
          // "" do Stop com o estado já idle: mesma carência do handler de state — o bloco real
          // ainda está a caminho pelo tail do .jsonl.
          if (stateEvent?.state !== 'working') dropPreviewSoon();
          return;
        }
        cancelPreviewDrop();
        previewText = t;
        previewMd = !!ev.md;
        previewFull = !!ev.full;
        previewVivo = !!ev.vivo;
      } catch (err) {
        quadroFalhou('preview');
        // Engolir aqui congela a previa (texto E flag) no ultimo frame bom, sem rastro nenhum. O
        // erro nao pode derrubar o handler do SSE, mas tem que dar pra ver no dev.
        if (import.meta.env.DEV) console.debug('preview: evento ilegivel', err);
      }
    });

    // Sugestão do terminal: a frase cinza que o Tab aceita lá. Vazia = não há (ela nasce no fim do
    // turno e nem todo turno produz uma), e o backend a aposenta quando o turno seguinte começa.
    es.addEventListener('suggest', (e) => {
      noteAlive();
      try {
        sugestao = (JSON.parse(e.data) as { text?: string }).text ?? '';
      } catch {
        sugestao = '';
      }
    });

    // Árvore crua dos mods: o Hangar não sabe de que mod veio, só desenha os elementos. O servidor manda a vista
    // inteira, ou só o que mudou (`plugin_ui_delta`) a quem já tem a anterior.
    const onPluginUi = (e: { data: string }, delta: boolean) => {
      noteAlive();
      try {
        const data: unknown = JSON.parse(e.data);
        pluginRaw = delta ? applyPluginUiDelta(pluginRaw, data) : data;
        const s = parsePluginUi(pluginRaw);
        pluginLocalTab = followLocalTab(pluginPanes.map((p) => p.id), s.panes.map((p) => p.id), pluginLocalTab);
        pluginBand = s.above;
        pluginPanes = s.panes;
        pluginShownId = s.shownId;
        pluginColumns = s.columns;
        pluginSource = s.source;
      } catch {
        quadroFalhou(delta ? 'plugin_ui_delta' : 'plugin_ui');
      }
    };
    es.addEventListener('plugin_ui', (e) => onPluginUi(e, false));
    es.addEventListener('plugin_ui_delta', (e) => onPluginUi(e, true));

    es.addEventListener('plugin_toast', (e) => {
      noteAlive();
      try {
        const t = parsePluginToast(JSON.parse(e.data));
        if (t) showPluginToast(t);
      } catch {
        quadroFalhou('plugin_toast');
      }
    });

    es.addEventListener('saida', (e) => {
      noteAlive();
      try { commandOutput = parseCodexOutput(e.data); }
      catch { quadroFalhou('saida'); }
    });

    es.addEventListener('pensamento', (e) => {
      noteAlive();
      try {
        const t = (JSON.parse(e.data) as { text?: string }).text ?? '';
        if (t) {
          clearTimeout(pensamentoTimer);
          pensamentoTimer = undefined;
          pensamentoVivo = t;
        } else if (pensamentoVivo && pensamentoTimer === undefined) {
          pensamentoTimer = setTimeout(limparPensamento, 3000);
        }
      } catch {
        quadroFalhou('pensamento');
      }
    });

    es.addEventListener('ferramenta', (e) => {
      noteAlive();
      try {
        const t = (JSON.parse(e.data) as { text?: string }).text ?? '';
        if (t) {
          clearTimeout(ferramentaTimer);
          ferramentaTimer = undefined;
          const v = JSON.parse(t) as { nome?: string; input?: Record<string, unknown> };
          ferramentaViva = { nome: v.nome ?? 'tool', input: v.input ?? {} };
        } else if (ferramentaViva && ferramentaTimer === undefined) {
          ferramentaTimer = setTimeout(limparFerramenta, 3000);
        }
      } catch {
        quadroFalhou('ferramenta');
      }
    });

    // Reset de sessao (ex: /clear): o backend trocou de transcript. O dedup-por-id NAO limparia as
    // bolhas antigas (ids diferentes) -> zera tudo e recarrega o history do jsonl novo (vem limpo).
    es.addEventListener('reset', () => {
      noteAlive();
      // No diário também, não só no journal do servidor: o journal só existe no Linux, e este
      // evento é o único que APAGA a conversa da tela — sem ele registrado, "ficou vazio" e "nunca
      // carregou" são indistinguíveis no arquivo que a pessoa manda.
      diag.registrar({ evento: 'chat.reset', tela: 'chat', sessao: sessionName, req }, destino);
      lastEventId = null;   // transcript trocado (/clear): id do arquivo antigo não vale mais
      // A cauda do transcript antigo fica sob a chave dele e nunca mais é lida — a chave é o
      // `jsonl`, e o /clear abre outro. Não há o que apagar aqui.
      etagCauda = null;
      activityConversation += 1;
      events = [];
      sugestao = '';        // era do contexto que o /clear acabou de apagar
      pluginBand = null;    // idem: o mod redesenha para a conversa nova
      pluginRaw = null;
      pluginPanes = [];
      pluginShownId = undefined;
      pluginColumns = null;
      pluginSource = null;
      pluginLocalTab = null;
      retiredQueuedIds.clear();
      serverQueue = null;
      cancelQueueEdit();
      idIndex.clear();
      reseedDerived();          // zera activity/asstCount junto (loadHistory re-semeia com o novo)
      cancelPreviewDrop();
      previewText = '';
      limparPensamento();
      limparFerramenta();
      stateEvent = null;
      commandOutput = {};
      statsEvent = null;      // transcript novo -> a faixa zera junto (o backend recomeça o fold)
      loadHistory(false);
    });

    es.onerror = () => {
      // Erro REAL (TCP RST). FECHA o es (senao o auto-retry nativo vira uma 2ª maquina de retry
      // martelando em paralelo) e reagenda com backoff. Half-open nao cai aqui -> watchdog cobre.
      const estadoSSE = es?.readyState ?? 2;   // lido ANTES do close, que o zera pra CLOSED
      es?.close(); es = null;
      clearTimeout(watchdog);
      // `readyState` é o que separa os dois motivos que dão o mesmo `onerror`: CONNECTING (0) = o
      // navegador está tentando de novo (rede caiu, servidor reiniciou); CLOSED (2) = o servidor
      // recusou de vez (401, 404, sessão morreu). Sem ele o diário registrava "caiu" e a análise
      // parava aí.
      const motivo = estadoSSE === 0 ? 'reconectando (rede/servidor)' : 'fechado pelo servidor';
      diag.registrar({ evento: 'sse.caiu', nivel: 'erro', tela: 'chat', sessao: sessionName,
                       codigo: String(estadoSSE), ms: Date.now() - inicio,
                       espera_ms: sseRetryDelay, detalhe: motivo, req }, destino);
      if (currentState === 'dead' || !alive) return;
      cairaAntes = true;
      // CLOSED = recusa definitiva (404/401): insistir a cada 30s não muda a resposta — medido
      // 2h14 de laço, duas madrugadas seguidas, numa sessão que o servidor dizia não existir.
      // Para, e deixa a pessoa tentar de novo (ou o onVisible, quando a aba voltar).
      if (estadoSSE === 2) { void avaliarRecusa(); return; }
      reagendarSSE();
    };
  }

  function reagendarSSE() {
    clearTimeout(reconnectTimer);
    reconnectTimer = setTimeout(connectSSE, sseRetryDelay);
    sseRetryDelay = Math.min(sseRetryDelay * 2, SSE_RETRY_MAX);
  }

  // CLOSED nao distingue "sessao nao existe" de "proxy sem backend": o `tailscale serve` responde
  // 502 na hora durante um reinicio e o EventSource fecha igual a um 404. A lista desempata.
  async function avaliarRecusa() {
    let recusa: boolean;
    try {
      const rows = await getSessions(sessionServer());
      recusa = !rows.some((s) => s.name === sessionName) || ++sseRecusasSeguidas >= SSE_RECUSAS_MAX;
    } catch (e) {
      const status = (e as Error & { status?: number }).status;
      // 410: o servidor da sessão saiu da lista.
      recusa = status === 401 || status === 403 || status === 410;
    }
    if (!alive || es || currentState === 'dead') return;
    if (recusa) sseRecusado = true;
    else reagendarSSE();
  }

  // App voltou pro foreground (mobile suspende a conexão no background). Reconecta primeiro para o
  // texto vivo não esperar o REST; a cauda ordenada chega em paralelo e fecha qualquer buraco longo.
  async function onVisible() {
    if (document.visibilityState !== 'visible') return;
    // Segura watchdog/retry DURANTE o re-seed: no wake do iOS o watchdog vencido disparava um
    // connectSSE proprio e o onVisible outro logo atras — 2 reconexoes + replay em toda volta.
    // O iOS roda o watchdog vencido ANTES do visibilitychange: a conexão que ele acabou de abrir
    // fica. Só essa — uma aberta pelo backoff pode ser a mesma tentativa presa na rede que caiu.
    sseRetryDelay = SSE_RETRY_MIN;   // rede provavelmente voltou: reconexao rapida de novo
    if (!es || Date.now() - reabertoPeloWatchdogEm > 1500) {
      clearTimeout(watchdog);
      clearTimeout(reconnectTimer);
      cairaAntes = false;   // a cauda vem logo abaixo; a conexão nova não precisa buscar de novo
      connectSSE();
    }
    await ressincronizarCauda();
  }

  // Cauda do /history fundida com o que chegou ao vivo: fecha o buraco de um background ou de uma
  // queda do stream.
  async function ressincronizarCauda() {
    const signal = newHistLoad();   // aborta a carga de fundo que ficou pendurada no background
    const g = histGen;
    const before = new Set(events);
    try {
      // So a CAUDA: o buraco do background e no FIM da conversa, e o historico antigo ja esta em
      // memoria — re-baixar o jsonl inteiro a cada volta pro foreground era o custo que sobrava.
      const fresh = await getHistory(sessionName, TAIL_FIRST, signal, undefined, sessionServer());
      if (g !== histGen || !alive) return;   // resposta velha/pos-destroy: NAO sobrescreve nem conecta
      const gap = !hasSeam(fresh, events);
      events = mergeAposentando(fresh, {
        cachedEvents: before, removedIds: retiredQueuedIds,
      });
      rebuildIndex();
      reseedDerived();
      // Sem sobreposição, recupera também o histórico anterior à nova cauda.
      if (gap) loadOlderInBackground(g);
    } catch (err) {
      // Com bolha na tela, seguir calado está certo: é um blip, e o SSE re-sincroniza.
      // Com a lista VAZIA, não: o `connectSSE` abaixo retoma pelo `lastEventId`, e quando um
      // `reset` acabou de zerar a lista esse id também foi zerado — não há de onde retomar e
      // ninguém mais recarrega. O resultado era a tela sem uma bolha, sem aviso e sem o botão de
      // tentar de novo, até sair da sessão e voltar (relatado em 26/08/2026).
      if (!isAbortError(err) && g === histGen && alive && events.length === 0) {
        error = isTimeoutError(err) ? m.chat_historico_sem_resposta()
          : err instanceof Error ? err.message : m.chat_erro_carregar_historico();
      }
    }
    if (g !== histGen || !alive) return;
  }

  // Conversa à vista: o servidor sabe que a pessoa está nela (convite não informa).
  // O chat do par e o arquivo aberto ficam por cima desta.
  $effect(() => {
    const server = listOwnServers().find((s) => s.id === chatServerId);
    if (!server || peerChat || visorAberto) return;
    return watchAttention(viewingToggle(server, sessionName));
  });

  onMount(() => {
    alive = true;
    connectSSE();
    document.addEventListener('visibilitychange', onVisible);
    void loadHistory();
  });

  onDestroy(() => {
    // Guarda a CAUDA, não a conversa inteira: o que faz a tela pintar é a janela de 120 da
    // MessageList, e cachear megabytes só moveria o custo de lugar. O validador vai junto — é ele
    // que a próxima entrada manda no `If-None-Match`. Ele pode estar atrasado em relação aos
    // eventos (o SSE acrescentou depois da resposta do /history), e isso é seguro na direção certa:
    // o servidor devolve a cauda inteira de novo em vez de um 304 sobre dado que mudou.
    if (events.length) {
      guardarCaudaChat(servidorDaCauda, sessionJsonl,
                       { eventos: events.slice(-TAIL_FIRST), etag: etagCauda });
    }
    alive = false;   // connectSSE/onVisible em voo viram no-op — sem EventSource fantasma
    histGen++;
    histAbort?.abort();   // e o /history em voo para de baixar (nao so de ser aplicado)
    es?.close();
    clearTimeout(watchdog);
    clearTimeout(reconnectTimer);
    clearTimeout(queueAbsentTimer);
    cancelPreviewDrop();
    document.removeEventListener('visibilitychange', onVisible);
  });

  // Layout teclado-safe (ver lib/keyboardInset). Dentro do modal do par a tela NÃO é a viewport: lá
  // manda a altura do modal. No desktop não há teclado virtual e o fit sobrescreveria o height:100%
  // que acompanha a pane (que encolhe com o TerminalPanel).
  $effect(() => {
    if (!screenEl || nested || desktop) return;
    return fitKeyboard(screenEl);
  });

  // Mede a altura do dock (composer) e expoe via prop pra lista. ResizeObserver dispara SO quando
  // o composer muda de tamanho (anexo, multilinha, botao stop) — NAO na animacao do teclado
  // (composer mantem a altura) — entao nao reintroduz o glitch da NavBar.
  $effect(() => {
    if (!dockEl) return;
    let raf = 0;
    const ro = new ResizeObserver(() => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        if (!dockEl) return;
        const h = Math.round(dockEl.getBoundingClientRect().height);
        if (Math.abs(h - dockH) > 2) dockH = h;
      });
    });
    ro.observe(dockEl);
    return () => { cancelAnimationFrame(raf); ro.disconnect(); };
  });

  // A altura do dock e medida aqui, mas quem precisa dela tambem vive FORA desta arvore (a barra de
  // TTS e montada no App.svelte, que sobrevive a remontagem do Chat). Publicar na raiz e o que da
  // a ela o mesmo valor medido, em vez de um numero fixo que nao acompanha composer multi-linha nem
  // teclado do celular.
  $effect(() => {
    document.documentElement.style.setProperty('--cp-dock-h', `${dockH}px`);
  });

  // Mede a navbar (overlay) -> --nav-h, pra lista clarear a 1a msg e rolar por baixo. Igual ao dock.
  $effect(() => {
    if (!navEl) return;
    let raf = 0;
    const ro = new ResizeObserver(() => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        if (!navEl) return;
        const h = Math.round(navEl.getBoundingClientRect().height);
        if (Math.abs(h - navH) > 2) navH = h;
      });
    });
    ro.observe(navEl);
    return () => { cancelAnimationFrame(raf); ro.disconnect(); };
  });

  // Quantas msgs estão ESPERANDO o turno atual — o número do chip de fila do Kimi. Conta só o evento
  // sintético "queued-" da fila durável do backend (visível em TODO cliente): o eco local (`pending`)
  // é o POST ainda em voo, e o dedup o troca pelo "queued-" assim que a fila grava a entrada.
  // `desistiu` fora: aquela não está na fila, está perdida (a TUI engoliu as teclas).
  // Duas travas de propósito: (1) só Kimi, Codex e Claude oferecem o chip; sem isto TODA sessão
  // pagava um scan O(n) sobre `events` a cada evento novo do SSE (o arquivo já trocou o
  // `deriveActivity` por fold incremental pelo mesmo motivo); (2) `kind === 'user_msg'` — o prefixo
  // "queued-" tem DOIS produtores no backend: a fila durável (`pqueue.py`, user_msg) e o aviso de
  // subagente que terminou (`transcript.py`, `queued-task:<id>`, tool_result). Sem o kind, um
  // agente de fundo terminando contaria como mensagem na fila.
  const filaCount = $derived(
    (queuePanelShown && sessionProvider !== 'kimi')
    || (sessionProvider !== 'kimi' && sessionProvider !== 'codex' && !(sessionProvider === 'claude' && !desktop) && !sessionHeadless)
      ? 0
      : queuedMessages(events, sessionProvider, sessionHeadless).length,
  );

  // "mandar agora" (chip da fila): o ctrl-s promove a fila da TUI pro turno em curso. Com
  // promoted=true o backend JÁ baixou a fila durável — tira as bolhas "queued-" na hora, porque o
  // user_msg real só é gravado no wire no FIM do turno (medido: ~34s depois do ctrl-s) e até lá
  // nada mais derrubaria o chip: ele ficava aceso e clicável o turno inteiro sobre um no-op.
  async function steerAgora(): Promise<boolean> {
    const r = await steerSession(sessionName, undefined, sessionServer());
    if (r.queued_ids?.length) {
      const sent = new Set(r.queued_ids);
      events = events.map(e => sent.has(e.id) ? { ...e, queued_delivered: true } : e);
    }
    if (!r.promoted) return (r.confirmed ?? 0) > 0;
    dropQueuedBubbles(events.filter((e) => e.kind === 'user_msg' && e.id?.startsWith('queued-')).map((e) => e.id));
    return true;
  }

  let pendingSeq = 0;

  // Toggle "mandar pros dois" (pareada): quando ligado, o prompt vai pra ESTA sessão E pro par
  // via /broadcast (mesma esteira do /input por sessão, fila durável). Fica ligado até o usuário
  // desligar — mas RESETA quando o par muda (troca/despareamento): sem isto, desparear de B e
  // parear com C reacendia o toggle invisível e o próximo envio ia pra C sem o usuário pedir.
  let sendToPair = $state(false);
  $effect(() => {
    void pairPeersKey;
    sendToPair = false;
  });

  async function handleSend(text: string, steer = false, onlyThisSession = false) {
    if (abrirBtwSe(text)) return;
    revealOnSend();
    if (isCodex && /^\/compact(?:\s|$)/.test(text.trim())) {
      await sendInput(sessionName, text, sessionServer());
      return;
    }
    // Eco imediato SEMPRE (não só em 'working'): o transcript só grava a msg quando o TURNO dela
    // começa — sessão ocupada num turno longo deixava a msg invisível por minutos, e a corrida de
    // estado (flip idle->working no instante do envio) derrubava até o eco condicional antigo
    // ("mandei e sumiu"). O dedup abaixo reconcilia contra o evento real em qualquer estado.
    const pendingId: string | null = `pending-${pendingSeq++}`;
    // Em idle a mensagem é digitada na hora: o eco atenuado parecia mensagem entrando na fila.
    pending = [...pending, { id: pendingId, text, solid: currentState === 'idle', afterId: userMessages(events).findLast((m) => !m.id.startsWith('queued-'))?.id }];
    try {
      let consumed = false;
      if (steer && (sessionProvider === 'codex' || sessionHeadless)) {
        consumed = (await steerSession(sessionName, text, sessionServer()))?.consumed === true;
      } else if (!onlyThisSession && sendToPair && pairPeers?.length && !text.trimStart().startsWith('/')) {
        // Slash-command nunca em broadcast (o backend rejeita; mesmo racional do /api/broadcast).
        // /broadcast responde 200 com resultado POR sessão — falha individual (pane de membro
        // morto) não rejeita a promise; sem conferir, o envio pro grupo falhava calado.
        const results = await broadcast([sessionName, ...pairPeers], text, sessionServer());
        const failed = Object.entries(results).filter(([, r]) => !r.ok);
        if (failed.length) {
          const ok = Object.keys(results).filter((n) => results[n].ok);
          throw new Error(
            `${ok.length ? m.chat_chegou_mas({ n: ok.join(', ') }) : ''}${m.chat_nao_chegou_em()}` +
            `${failed.map(([n]) => n).join(', ')} (${formataErro(failed[0][1].error) ?? m.board_falha_envio()})`
          );
        }
      } else {
        consumed = (await sendInput(sessionName, text, sessionServer()))?.consumed === true;
      }
      if (consumed) pending = pending.filter((p) => p.id !== pendingId);
    } catch (err) {
      console.error('sendInput error:', err);
      // Falhou o envio -> remove o pending que adicionamos (nao ficou enfileirado).
      if (pendingId) pending = pending.filter((p) => p.id !== pendingId);
      throw err; // propaga pro Composer mostrar o erro e NAO limpar o input
    }
  }

  // Dedup: solta o pending quando o transcript (SSE) traz a msg real. Casa por texto NORMALIZADO
  // e tambem por LINHA — o Claude Code funde varias msgs enfileiradas numa so (separadas por \n),
  // entao "msg1\nmsg2" casa tanto "msg1" quanto "msg2". Idempotente (length estabiliza).
  $effect(() => {
    if (pending.length === 0) return;
    // Legenda vazia (imagem sem texto) nao casa por texto -> cai no solidify do idle, nao trava aqui.
    const entregue = pendingEchoDelivered(userMessages(events));
    const next = pending.filter((p) => !entregue(p.text, p.afterId));
    if (next.length !== pending.length) pending = next;
  });

  // Solidificar a fila: msgs enviadas enquanto o Claude trabalha NEM sempre viram entrada no
  // transcript dele (so as enviadas com ele ocioso viram um prompt gravado). Entao nao da pra
  // apagar o eco (sumiria — era o bug). Quando ele volta a idle (consumiu a fila), SOLIDIFICA o
  // pending no lugar: vira bubble normal (sem opacidade), parte do fluxo. O reconcile acima ainda
  // remove os que casarem com o transcript (evita duplicar quando o Claude Code de fato grava).
  let prevState: State = 'idle';
  $effect(() => {
    const s = currentState;
    if (prevState !== 'idle' && s === 'idle' && pending.some((p) => !p.solid)) {
      pending = pending.map((p) => ({ ...p, solid: true }));
    }
    prevState = s;
  });

  // Dropa o preview quando: (a) um NOVO bloco de assistente COMMITA (vira bubble real), ou (b) sai de
  // working (turn acabou / só-tool / interrompido). (a) é o sinal timing-safe: o FRONT sabe o que já
  // mostrou — não depende de QUANDO o texto cai no .jsonl. Quando o bloco vira bubble, o preview dele
  // não é mais necessário e some; reaparece sozinho quando o PRÓXIMO bloco começa a streamar (o broker
  // reemite). Mata a duplicata (preview + bubble do mesmo bloco) na raiz, sem comparar texto.
  // Tira crase E marcadores de markdown (* _ ~ # >): o preview vem do pane JÁ RENDERIZADO (sem
  // markdown), o .jsonl tem o markdown cru -> sem tirar, "**Confirma**" != "Confirma" e o preview
  // duplicado de uma msg com formatação NÃO casava com a commitada (ficava como bolha fantasma).
  // Marcador de lista no início da linha sai junto: a TUI pinta `- item` como `• item` (mesma
  // regra do _norm do backend, em app/preview.py).
  const _norm = (s: string) => s.replace(/^\s*[-•◦▪]\s+/gm, '').replace(/[`*_~#>]/g, '').replace(/\s+/g, ' ').trim();
  // Contador INCREMENTAL de assistant_msg (mantido no handler do SSE + reseedDerived): o effect
  // abaixo rodava um loop no `events` inteiro A CADA frame de preview (~150ms em streaming) só pra
  // detectar um commit novo — O(n) por frame em sessão longa.
  let asstCount = $state(0);
  function countAssts(evs: ChatEvent[]): number {
    let c = 0;
    for (const e of evs) if (e.kind === 'assistant_msg' && e.text) c++;
    return c;
  }
  let _asstSeen = 0;
  $effect(() => {
    // CRÍTICO: ler previewText AQUI no topo, SEMPRE -> em Svelte 5 a dep só é rastreada se LIDA na
    // execução. Se a gente retornasse antes de ler (caminho idle), o effect não re-rodaria quando o
    // broker REEMITISSE o preview no idle -> o tail ficava (a duplicata que não saía). Lendo aqui, o
    // effect re-roda a cada update do preview e limpa.
    const pv = previewText;
    const committed = asstCount > _asstSeen;
    _asstSeen = asstCount;
    if (!pv) return;
    // (a) bloco novo commitou -> dropa na hora (o texto já está na tela como bolha).
    if (committed) { cancelPreviewDrop(); previewText = ''; return; }
    // (b) saiu de working -> CARÊNCIA, não drop imediato (o assistant_msg ainda vem pelo tail;
    // zerar aqui era um dos três donos do pisca de fim de turno). Segue pro (c): se o texto já é
    // bolha, o drop imediato de lá resolve a duplicata sem esperar o timer.
    // `stateEvent &&` porque "ainda não chegou estado nenhum" NÃO é "saiu de working": currentState
    // nasce 'idle' por default, e na abertura da conversa o preview chega ANTES do primeiro evento
    // `state` (o broker publica o texto do pane na inscrição; o state vem no tick seguinte). Sem o
    // guard, abrir a conversa no meio de um turno longo apagava a prévia na hora — e como o broker
    // só reemite em MUDANÇA do pane, um bloco parado (um painel de tarefas, p.ex.) não voltava mais.
    if (stateEvent && currentState !== 'working') dropPreviewSoon();
    // (c) residual coberto por QUALQUER das últimas msgs commitadas (não só a última): entre turnos o
    // pane ainda mostra o bloco anterior como "● tail" e o broker reemite -> dropa se já é bolha.
    const p = _norm(pv);
    if ([...p].length >= 16) {
      let seen = 0;
      for (let i = events.length - 1; i >= 0 && seen < 6; i--) {
        const e = events[i];
        if (isAgentSpeech(e) && e.text) {
          seen++;
          if (_norm(e.text).includes(p)) { cancelPreviewDrop(); previewText = ''; return; }
        }
      }
    }
  });

  // Slash commands gerais do Claude Code (ex: /clear, /compact) -> sessao viva. Modelo e
  // esforco NAO passam por aqui: vao pelos popovers de modelo/esforco -> endpoint /model-effort.
  // `/btw` não é mensagem nem entra na fila: abre a folha de pergunta lateral, que dirige o
  // overlay da TUI. Só Claude tem o comando; nos outros providers segue como texto.
  function abrirBtwSe(text: string): boolean {
    const btw = /^\/btw(?:\s+([\s\S]*))?$/i.exec(text.trim());
    if (!btw || (sessionProvider ?? 'claude') !== 'claude') return false;
    btwPergunta = (btw[1] ?? '').trim();
    btwOpen = true;
    return true;
  }

  async function handleCommand(cmd: string) {
    if (abrirBtwSe(cmd)) return;
    revealOnSend();
    try {
      await sendInput(sessionName, cmd, sessionServer());
    } catch (err) {
      mostrarAviso(err);
    }
  }

  // Recusa do backend ao responder (opção pelo picker ou pergunta pelo stepper). O caso comum é o
  // 409 do painel de terminal aberto ("Terminal aberto nesta sessao..."): antes o catch só fazia
  // console.error e tocar o botão não fazia ABSOLUTAMENTE NADA, em silêncio — o backend recusava e
  // a tela ficava igual. `err.message` já vem limpo (o `detail` do FastAPI, api.ts:errorDetail),
  // então mostra o texto do servidor: ele explica o motivo E a saída ("Feche o painel pra responder
  // por aqui"). Some sozinho depois de 8s, ou no toque — não é estado, é aviso.
  let avisoErr = $state('');
  let avisoErrTimer: ReturnType<typeof setTimeout> | undefined;
  // Problema publicado pelo backend (processo caiu, turno com erro, sem resposta): linha discreta
  // acima do composer enquanto durar. Dispensar vale só pra este problema; outro volta a aparecer.
  let problemaDispensado = $state<string | null>(null);
  const problemaAtual = $derived(stateEvent?.problema ?? listOnlyProblem(sessaoAtual?.problema));
  $effect(() => {
    if (!problemaAtual) problemaDispensado = null;   // ocorrência nova aparece de novo
  });
  const problemaChave = $derived(problemaAtual ? `${problemaAtual}\n${stateEvent?.problema_detalhe ?? ''}` : null);
  const faixaProblema = $derived.by(() => {
    if (!problemaChave || problemaChave === problemaDispensado) return null;
    // O painel "Na fila" já mostra este aviso com o Reabrir; repetir aqui o leitor de tela anunciaria duas vezes.
    if (stateEvent?.problema === DELIVERY_STALLED && queuePanelShown && queueList.entries.length > 0) return null;
    const texto = textoProblema(problemaAtual);
    if (!texto) return null;
    // Hook que barrou o prompt, ou código e motivo da falha do runtime: o detalhe é a informação
    // inteira, não cabe cortar.
    const inteiro = stateEvent?.problema === 'codex_prompt_bloqueado' || stateEvent?.problema === 'runtime_falhou';
    const detalhe = stateEvent?.problema_detalhe?.split('\n')[0].slice(0, inteiro ? 300 : 80);
    return detalhe ? `${texto} — ${detalhe}` : texto;
  });

  // Mensagem minha numa oculta a traz de volta; com outras ocultas no grupo dela, pergunta se voltam junto.
  // O grupo não muda: só a marca de oculta sai, cada uma no próprio servidor.
  // A linha só perde a marca na lista seguinte: outro envio até lá não repete o pedido nem a pergunta.
  let revealOthers = $state<AggSession[]>([]);
  let revealedAt = 0;
  const revealError = (e: unknown) => formataErro(e) ?? (e instanceof Error ? e.message : String(e));
  function revealOnSend() {
    const rows = sessionsStore.rows;
    const row = rows.find((r) => r.serverId === chatServerId && r.name === sessionName);
    if (!row?.hidden_from_list || Date.now() - revealedAt < 10_000) return;
    revealedAt = Date.now();
    const server = listOwnServers().find((s) => s.id === chatServerId);
    if (!server) return;
    showSession(server, sessionName).catch((e: unknown) => mostrarAviso(m.session_show_failed({ error: revealError(e) })));
    revealOthers = groupShowTargets(row, rows);
  }
  async function showRevealOthers() {
    const targets = revealOthers;
    revealOthers = [];
    const results = await Promise.allSettled(targets.map((t) => {
      const server = listOwnServers().find((s) => s.id === t.serverId);
      return server ? showSession(server, t.name) : Promise.reject(new Error(m.convidados_servidor_fora_da_lista()));
    }));
    const failed = results.flatMap((r, i) => (r.status === 'rejected' ? [`${targets[i].name} (${revealError(r.reason)})`] : []));
    if (failed.length) mostrarAviso(m.session_show_group_skipped({ names: failed.join(', ') }));
  }

  function mostrarAviso(err: unknown) {
    clearTimeout(avisoErrTimer);
    avisoErr = typeof err === 'string' ? err
      : err instanceof Error ? err.message : m.chat_nao_deu_enviar_resposta();
    avisoErrTimer = setTimeout(() => (avisoErr = ''), 8000);
  }

  // ── Atalhos configuráveis da fileira (lib/shortcuts.svelte.ts) ─────────────
  // Globais e depois os do projeto da sessão (carregando ou com erro, ficam só os globais).
  const projectShortcuts = $derived(projectShortcutsFor(sessionName, sessionServer()));
  const projectShortcutsErr = $derived(projectShortcutsError(sessionName, sessionServer()));
  const shortcuts = $derived(mergeProjectShortcuts(shortcutsFor(), projectShortcuts?.items));
  // Só os customizados: no celular os internos já têm os botões/entradas de sempre — duplicar
  // Terminal/Anexos dentro do "⋯" seria a mesma ação com dois nomes.
  const customShortcuts = $derived(customOf(shortcuts));
  $effect(() => {
    // A fileira segue no conjunto nativo; o erro de verdade aparece ao abrir a tela de Atalhos.
    loadShortcuts().catch((err) => console.error('shortcuts load error:', err));
  });
  $effect(() => {
    // O erro fica no store e aparece numa linha onde moram os blocos. Convite não tem a rota.
    if (isActiveInvite()) return;
    loadProjectShortcuts(sessionName, sessionServer()).catch((err) => console.error('project shortcuts load error:', err));
  });
  // Atalho com a flag "confirmar antes": segura aqui e o ConfirmSheet decide.
  let pendingShortcut = $state<ShortcutSendText | ShortcutShell | null>(null);

  function triggerShortcut(s: ShortcutSendText | ShortcutShell) {
    // Com o terminal vivo o clique para ou responde: a folha de confirmação é só para rodar.
    if (s.confirm && !(s.type === 'shell' && shortcutTerminal(s)?.alive)) { pendingShortcut = s; return; }
    void runShortcut(s);
  }

  // Cada execução vira uma aba no painel de terminal. O painel não abre sozinho: a aba só vai pra
  // frente, e fica listada (inclusive a que falhou, com a saída inteira) até alguém fechar.
  const tileHangar = (key: string) => hangarForShortcut(chatServerId, key);
  const tileSessionTerminal = (key: string) => sessionTerminalFor(chatServerId, sessionName, key);
  function tileServer() {
    const server = sessionServer();
    if (!server) throw new Error(m.servidor_nao_existe());
    return server;
  }
  // Segundo toque com o fechamento em curso não repete o pedido. Só estes códigos dizem que o
  // terminal já saiu: outro 404 (servidor sem a rota) deixa ele vivo e tem que aparecer.
  const TERMINAL_GONE = ['erro_shortcut_terminal_inexistente', 'erro_hangar_terminal_inexistente'];
  const closingTerminals = new Set<string>();
  async function stopTerminal(id: string, close: () => Promise<unknown>) {
    if (closingTerminals.has(id)) return;
    closingTerminals.add(id);
    try { await close(); }
    catch (err) { if (!TERMINAL_GONE.includes((err as { code?: string } | null)?.code ?? '')) throw err; }
    finally { closingTerminals.delete(id); }
  }

  // Identidade do atalho clicado: a mesma que os tiles usam (`hangarKeyOf`).
  function shortcutKeyOf(s: ShortcutShell): string {
    const scoped = shortcuts.find((x) => x.shortcut === s);
    return hangarKeyOf(scoped?.scope ?? 'global', s.id, projectShortcuts?.key);
  }
  function shortcutTerminal(s: ShortcutShell) {
    const key = shortcutKeyOf(s);
    return runsInHangar(s) ? hangarForShortcut(chatServerId, key) : sessionTerminalFor(chatServerId, sessionName, key);
  }

  // `confirmed`: quem confirmou pediu para rodar, então um terminal que surgiu com a folha aberta não é parado.
  async function rodarAtalhoShell(s: ShortcutShell, confirmed: boolean) {
    if (runsInHangar(s)) { await runInHangar(s, confirmed); return; }
    const shortcutKey = shortcutKeyOf(s);
    // Pergunta pendente do terminal deste atalho: o clique abre a pergunta em vez de rodar outro.
    // Rodando sem pergunta, o clique para o terminal dele.
    const current = sessionTerminalFor(chatServerId, sessionName, shortcutKey);
    if (current?.alive && current.question) { openQuestion(chatServerId, sessionName, current.id); return; }
    const key = atalhoKey;
    if (current?.alive && !confirmed) {
      try { await stopTerminal(current.id, () => closeShortcutTerminal(tileServer(), sessionName, current.id)); }
      finally { await refreshShortcutTerminals(key).catch(() => null); }
      return;
    }
    try {
      const r = await runShortcutShell(sessionName, s.command, s.label, s.pasta, { key: shortcutKey, ask: answersInApp(s) }, sessionServer());
      if (r.terminal) focusShortcutTerminal(key, r.terminal.id);
    } finally {
      const lista = await refreshShortcutTerminals(key).catch(() => null);
      const ultimo = lista?.at(-1);
      if (ultimo && !shortcutTerminals.focus[key]) focusShortcutTerminal(key, ultimo.id);
    }
  }

  let runningCode = false;
  let runCodeActive = true;
  onDestroy(() => { runCodeActive = false; });
  async function runCommandFromMessage(command: string, language?: string) {
    if (runningCode || !command.trim()) return;
    const server = listServers().find((item) => item.id === chatServerId);
    if (!server) { mostrarAviso(m.servidor_nao_existe()); return; }
    runningCode = true;
    let unsupported = false;
    let mayHaveStarted = true;
    const requestKey = `run-code:${globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`}`;
    try {
      await runCodeCommand(server, sessionName, command.trim(), language, requestKey);
    } catch (error) {
      const status = (error as { status?: number } | null)?.status;
      unsupported = status === 404;
      mayHaveStarted = status == null || status === 422 || status >= 500;
      mostrarAviso(unsupported ? m.code_run_update_server() : error);
    } finally {
      let list = mayHaveStarted ? await refreshShortcutTerminals(atalhoKey).catch((error) => { mostrarAviso(error); return null; }) : null;
      let created = list?.find((term) => term.key === requestKey);
      if (!created && mayHaveStarted && runCodeActive) {
        await new Promise<void>((resolve) => setTimeout(resolve, 1000));
        list = await refreshShortcutTerminals(atalhoKey).catch((error) => { mostrarAviso(error); return null; });
        created = list?.find((term) => term.key === requestKey);
      }
      if (created && runCodeActive) {
        focusShortcutTerminal(atalhoKey, created.id);
        await tick();
        xtermOpen = true;
      } else if (mayHaveStarted && runCodeActive) {
        mostrarAviso(m.code_run_not_found());
      }
      runningCode = false;
    }
  }

  // Cópia única do servidor: perguntando abre a pergunta; rodando, o clique a para; parado, roda.
  async function runInHangar(s: ShortcutShell, confirmed: boolean) {
    const shortcutKey = shortcutKeyOf(s);
    const current = hangarForShortcut(chatServerId, shortcutKey);
    if (current?.alive && current.question) { openQuestion(chatServerId, '', current.id); return; }
    if (current?.alive && !confirmed) { await stopTerminal(current.id, () => closeHangarTerminal(tileServer(), current.id)); return; }
    let r;
    try {
      r = await runShortcutShell(sessionName, s.command, s.label, s.pasta,
        { key: shortcutKey, hangar: true, home: hangarHome(s), ask: answersInApp(s) }, sessionServer());
    } catch (err) {
      if (err instanceof OutdatedServerError) throw new Error(m.hangar_servidor_desatualizado());
      throw err;
    }
    if (r.reused && !r.focused && r.terminal) {
      requestHangarTab(chatServerId, r.terminal.id);
      abrirTerminalReal();
    }
  }

  async function runShortcut(s: ShortcutSendText | ShortcutShell, confirmed = false) {
    // Importado com a credencial em branco: rodar mandaria o marcador literal. Com terminal vivo o
    // toque não roda nada, só para ou responde.
    const falta = shortcutMissingSecret(s);
    if (falta && !(s.type === 'shell' && shortcutTerminal(s)?.alive)) { mostrarAviso(new Error(m.atalhos_segredo_falta({ nome: falta }))); return; }
    // O 202 do shell é só "o processo nasceu", e o handleSend lança pro Composer mostrar — aqui
    // não há Composer no meio, então sem este aviso o clique falho não faz NADA em silêncio.
    try {
      if (s.type === 'shell') await rodarAtalhoShell(s, confirmed);
      else if (sendsDirect(s)) await handleSend(s.text);
      else await composerRef?.prefillText(s.text);
    } catch (err) {
      console.error('shortcut error:', err);
      mostrarAviso(err);
    }
  }

  // Chip "de: X" do recado. `X` pode ser `servidor::sessao`: abrir isso como nome no servidor ativo
  // dava "sessão não encontrada".
  async function abrirRemetente(from: string) {
    const cache = sessionsStore.identities;
    // Servidor fora do ar segura a resposta até o timeout: se a pessoa já saiu desta tela, o clique
    // velho não pode trocar o servidor ativo nem navegar por cima do que ela abriu depois.
    const hashDoClique = window.location.hash;
    const destino = await destinoDoRemetente(from, listOwnServers(), chatServerId,
      async (s) => cache.get(s.id) ?? (await getIdentificador(s)).identificador);
    if (window.location.hash !== hashDoClique) return;
    if (!destino) { mostrarAviso(m.user_remetente_fora_do_aparelho({ n: from })); return; }
    if (destino.serverId && !selectServer(destino.serverId)) {
      mostrarAviso(m.user_remetente_fora_do_aparelho({ n: from }));   // removido durante a busca
      return;
    }
    onNavigateToChat(destino.name);
  }

  // Trava de um envio por vez (mesma do BoardCard): o /select agora le o cursor do picker, corrige
  // e so entao da Enter — dois toques rapidos leriam a mesma tela e se atropelariam no meio.
  let selBusy = $state.raw<{ interactionId: string | null | undefined } | null>(null);

  async function handleSelect(option: number, interactionId: string | null | undefined, text?: string) {
    if (selBusy && selBusy.interactionId === interactionId) return;
    const request = { interactionId };
    selBusy = request;
    clearTimeout(avisoErrTimer);
    avisoErr = '';
    try {
      if (text == null) await selectOption(sessionName, option, interactionId, sessionServer());
      else await selectOption(sessionName, option, interactionId, sessionServer(), text);
    } catch (err) {
      console.error('selectOption error:', err);
      if ((codexPreThread ? codexPayload?.interaction_id : stateEvent?.interaction_id) === interactionId) mostrarAviso(err);
    } finally {
      if (selBusy === request) selBusy = null;
    }
  }

  // Múltipla escolha: enviar o que já foi marcado. Toque em opção só ALTERNA ali (ver
  // terminal_input.submeter_multipla) — sem isto dava pra marcar e não dava pra enviar.
  async function handleSubmitSelected(interactionId: string | null | undefined) {
    if (selBusy && selBusy.interactionId === interactionId) return;
    const request = { interactionId };
    selBusy = request;
    clearTimeout(avisoErrTimer);
    avisoErr = '';
    try {
      await submitSelected(sessionName, interactionId, sessionServer());
    } catch (err) {
      console.error('submitSelected error:', err);
      if (stateEvent?.interaction_id === interactionId) mostrarAviso(err);
    } finally {
      if (selBusy === request) selBusy = null;
    }
  }

  // Botão "descartar" da bolha que o backend desistiu de entregar: tira a entrada da fila durável
  // e a bolha da tela. Só no sucesso — a bolha sumir com a entrada ainda na fila voltaria no
  // próximo reload, que é o "fantasma" que ela existe pra evitar.
  async function descartarFila(entryId: string) {
    try {
      await descartarDaFila(sessionName, entryId, sessionServer());
    } catch (err) {
      mostrarAviso(formataErro(err));
      return;
    }
    dropQueuedBubbles([`queued-${entryId}`]);
  }

  // Tira da conversa as bolhas da fila dadas pelo id de bolha (`queued-<id>`).
  function dropQueuedBubbles(ids: Iterable<string>) {
    const drop = new Set(ids);
    if (!drop.size) return;
    events = events.filter((e) => !drop.has(e.id));
    rebuildIndex();
  }

  // ── Painel "Na fila" (celular) ─────────────────────────────────────────────
  // Uma ação por vez: os botões do painel ficam desativados enquanto o pedido está em voo.
  async function queueAction(run: () => Promise<unknown>) {
    if (queueBusy) return;
    queueBusy = true;
    try { await run(); } catch (err) { mostrarAviso(formataErro(err) ?? err); }
    finally { queueBusy = false; }
  }
  // Citações da mensagem em edição: o campo mostra só o texto digitado e elas voltam na frente ao gravar.
  let queueEditRefs = $state<ContextRef[]>([]);
  function startQueueEdit(id: string) {
    const entry = queueList.entries.find((e) => e.id === id);
    if (!entry || queueEdit?.entryId === id) return;
    const next = beginQueueEdit(entry, composerText, queueEdit);
    const split = splitContextRefs(entry.text);
    queueEditRefs = split?.refs ?? [];
    queueEdit = next.edit;
    composerText = split ? split.typed : next.composerText;
    void composerRef?.caretToEnd(true);
  }
  function leaveQueueEdit(text: string) {
    queueEdit = null;
    composerText = text;
    void composerRef?.caretToEnd();
  }
  function cancelQueueEdit() { if (queueEdit) leaveQueueEdit(queueEdit.savedDraft); }
  const submitQueueEdit = (text: string) => queueAction(async () => {
    const edit = queueEdit;
    if (!edit) return;
    // Texto igual ao da fila: só sai da edição, sem pedido.
    const next = queueEditPayload(composeWithContextRefs(citedRefs(queueEditRefs, text), text), queueList.entries.find((e) => e.id === edit.entryId)?.text);
    try {
      if (next !== null) await editQueuedMessage(sessionName, edit.entryId, next, sessionServer());
    } catch (err) {
      // Saiu da fila: a edição fecha já, com o aviso desta recusa; o efeito da saída não avisa de novo.
      if ((err as { code?: unknown })?.code === 'queue_entry_gone' && queueEdit === edit) {
        leaveQueueEdit(queueEditExitText(edit, composerText));
      }
      throw err;
    }
    if (queueEdit === edit) leaveQueueEdit(edit.savedDraft);
  });
  const removeQueued = (id: string) => queueAction(async () => {
    await cancelQueuedMessage(sessionName, id, sessionServer());
    // A bolha da entrada apagada sai junto: sem isto ela voltava à conversa ao deixar o painel.
    dropQueuedBubbles([`queued-${id}`]);
  });
  // `steered: false` = entrou na frente da fila e a conversa mostra a entrega; só a dica que não
  // apareceu a tempo (a mensagem fica para a próxima pausa) merece aviso.
  const steerQueued = (id: string) => queueAction(async () => {
    const r = await steerQueuedMessage(sessionName, id, sessionServer());
    if (r.code === 'queue_steer_hint_missing') mostrarAviso(m.native_queue_steer_hint_missing());
  });
  const reorderQueued = (id: string, before: string | null) =>
    queueAction(() => reorderQueuedMessage(sessionName, id, before, sessionServer()));

  async function handleInterrupt() {
    // Ao interromper, o Claude Code MANTEM a msg enfileirada no input -> proximo envio concatenava.
    // Se ha pendente, devolve o texto pro composer (editavel) e remove a bubble; pede clear ao backend
    // (2o Esc) pra limpar o input do terminal. Sem pendente: interrupt simples (sem clear -> sem rewind).
    const last = pending.length ? pending[pending.length - 1] : null;
    if (last) {
      composerText = last.text;
      pending = pending.filter((p) => p.id !== last.id);
    }
    try {
      await interrupt(sessionName, !!last, sessionServer());
    } catch (err) {
      mostrarAviso(err);
    }
  }

  // 409 (mismatch de verificação, ou painel de terminal aberto) ou erro inesperado.
  async function handleAnswer(answers: AnswerItem[], displayed: AskQuestionPayload) {
    const requestId = displayed.request_id;
    const interactionId = displayed.interaction_id;
    const native = displayed.provider === 'codex' || interactionId != null;
    const current = () => askPayload?.request_id === requestId && askPayload?.interaction_id === interactionId
      && askPayload?.questions === displayed.questions;
    try {
      const r = await answerQuestions(sessionName, answers, requestId, interactionId, sessionServer());
      if (!current()) return;
      if (!r.ok) throw new Error(m.native_action_uncertain());
      // Pergunta do Pi respondida com sucesso: o tool_result ainda demora ~1s pra aterrissar no
      // transcript — sem marcar a dispensa aqui, o sheet REABRIA nessa janela (pergunta ainda
      // pendente + askOpen false).
      if (askPiId) { askPiDismissed = askPiId; askPiId = null; }
      askOpen = false;
      // Plano B do backend: a resposta FOI entregue, mas como texto, e o Escape que fechou o
      // seletor vira "interrompido pelo usuário" em vermelho no transcript. Sem esta linha o
      // vermelho ficava sem legenda e parecia que a resposta tinha se perdido.
      if (r?.fallback) mostrarAviso(m.askq_enviada_como_texto());
    } catch (err) {
      if (!current()) return;
      // O protocolo nativo permite tentar de novo sem perder o rascunho da resposta.
      if (native) throw err;
      if (askPiId) { askPiDismissed = askPiId; askPiId = null; }
      askOpen = false;
      // O `/answer` TAMBÉM é guardado pelo 409 do painel de terminal (api.py, _recusa_se_painel_
      // aberto). Antes o catch dispensava a pergunta e abria o espelho calado: o usuário perdia o
      // stepper e não ficava sabendo por quê. Mostra o texto do servidor — ele explica a saída.
      mostrarAviso(err);
      // Espelho só quando NÃO é 409: o 409 é recusa deliberada (nada foi digitado no pane) e o
      // espelho é um ModalDialog que cobriria justamente o aviso que diz o que fazer. Nos demais
      // erros o estado é incerto e o espelho continua sendo a saída pra finalizar na mão — como
      // ele tapa a pílula, o aviso segue lá quando o usuário fechar (dentro dos 8s).
      if ((err as { status?: number })?.status !== 409) openMirror();
    }
  }
</script>

<svelte:window onkeydown={onGlobalKey} />

<div
  class="chat-screen"
  class:desktop
  class:split-pane={splitTab}
  class:with-context={desktop && showContextPanel}
  class:coluna-estreita={colunaEstreita}
  bind:clientWidth={larguraTela}
  bind:this={screenEl}
  style:--nav-h={navH + topInset + 'px'}
>
  <div class="sr-only" role="status">{stateAnnounce}</div>
  {#if splitTab}
    <!-- Aba fina do split: identidade + estado, nada de breadcrumb/ações (estilo "uma janela só").
         No FLUXO, antes do navbar-mount: conteúdo rola DENTRO do underlay e nunca passa por trás
         dela (a NavBar é overlay e paga esse preço; a aba não precisa). O mount fica vazio e mede
         0 → --nav-h zera e a lista começa logo abaixo da aba. -->
    <div class="split-tab">
      <span class="split-tab-dot" style:background={stateColors[currentState]} aria-hidden="true"></span>
      <span class="split-tab-nome">{sessionName}</span>
      {#if onCloseSplit}
        <button class="split-tab-fechar" onclick={onCloseSplit}
                aria-label={`${m.shell_fechar_painel_de()} ${sessionName}`} title={m.shell_fechar_painel()}>×</button>
      {/if}
    </div>
  {/if}
  <div class="navbar-mount" bind:this={navEl}>
    {#if !splitTab}
    <NavBar title={sessionName} subtitle={desktop ? null : serverLabel || null} conta={desktop ? null : contaChip} onContaTap={desktop ? undefined : () => (accountsOpen = true)} showBack={!desktop} onBack={onBack} onTitleTap={desktop ? undefined : openSwitcher} {crumbs} state={desktop ? currentState : undefined} stateLabel={codexWaitKey ? m.chat_codex_opening() : undefined} {status} onExpandUsage={() => (usageOpen = true)} limited={stateEvent?.limited ?? false} limitReset={stateEvent?.limit_reset ?? null} onOpenActivity={desktop && hasActivity ? () => (ctxPanel.aba = 'atividade') : undefined} {activityBadge} {activityRunning} onOpenTerminal={botaoTerminal ? abrirTerminalReal : undefined} terminalAlert={tuiOverlay && !mirrorOpen && !xtermOpen && !terminalPanelOpen} onOpenNavegador={desktop ? alternarNavegador : undefined} onOpenRun={desktop && !orqSession ? () => (runOpen = true) : undefined} {runRunning} onMenu={desktop ? undefined : () => (moreOpen = true)} onOpenAttachments={desktop ? () => (anexosOpen = true) : undefined} working={currentState === 'working'} providerLabel={providerBadge} onProviderTap={isCodex ? () => (limitsOpen = true) : undefined} loopLabel={loopChip?.label ?? null} loopColor={LOOP_TONE_COLOR[loopChip?.tone ?? 'muted']} onLoopTap={() => (loopSheetOpen = true)} />
    {#if renameSuggestion && renameServer}
      <RenameSuggestionStrip server={renameServer} {sessionName} suggestion={renameSuggestion} weak={renameWeak}
        onRenamed={(name) => { if (name !== sessionName) onNavigateToChat(name); }}
        onDismissed={() => (renameHidden = true)}
        onSuggested={renameSuggested} />
    {/if}
    {/if}
  </div>

  <!-- LoopSheet FORA do .navbar-mount: no desktop largo o mount fica display:none (a info migra
       pro painel de contexto) e um filho dele sumiria junto. -->
  {#if loopSheetOpen}
    <LoopSheet open={true} sessionName={sessionName} onClose={() => (loopSheetOpen = false)} />
  {/if}

  {#if desktop && showContextPanel}
  <!-- `display: contents`: o wrapper existe só pra ter um nó que o portal move; ele não pode
       virar caixa nenhuma, senão o painel deixa de ser o item flex da coluna do shell. -->
  <div class="ctx-portal" class:sem-destino={!ctxHost}
       {@attach (node: HTMLElement) => {
         ctxHost?.appendChild(node);
         // A limpeza é OBRIGATÓRIA: quem apaga o bloco é o Svelte, e ele apaga pelo trecho entre
         // as âncoras dele no Chat — onde o nó não está mais. Sem isto, trocar de sessão deixava
         // o painel da anterior pendurado no slot, e os dois dividiam a coluna.
         return () => node.remove();
       }}>
    <DesktopSessionContext
      toggleExterno={ctxToggleExterno}
      state={currentState}
      stateDetail={stateEvent?.label}
      {status}
      {pairPeers}
      {serverLabel}
      provider={sessionProvider}
      serverId={chatServerId}
      {sessionName}
      {events} {histGap} cwd={planSession?.cwd ?? null}
      onOpenTerminal={botaoTerminal ? abrirTerminalReal : undefined}
      onTrocarModo={modoTrocavel ? trocarModo : undefined}
      modoDestinoTerminal={sessionHeadless}
      modoBloqueado={!modoLivre || trocandoModo}
      onOpenNavegador={alternarNavegador}
      terminalAlert={tuiOverlay && !mirrorOpen && !xtermOpen && !terminalPanelOpen}
      onOpenRun={orqSession ? undefined : () => (runOpen = true)}
      {runRunning}
      onOpenAttachments={() => (anexosOpen = true)}
      {shortcuts}
      projectName={projectShortcuts?.name}
      projectError={projectShortcutsErr}
      projectKey={projectShortcuts?.key} hangarOf={tileHangar} sessionTerminal={tileSessionTerminal}
      onShortcut={triggerShortcut}
      onEditShortcuts={() => abrirConfig('atalhos', null, sessionName)}
      onOpenActivity={hasActivity ? () => (ctxPanel.aba = 'atividade') : undefined}
      {activity}
      processos={shellsVivos}
      abrirAgente={agenteAberto}
      onExpandUsage={() => (usageOpen = true)}
      limited={stateEvent?.limited ?? false}
      limitReset={stateEvent?.limit_reset ?? null}
      working={currentState === 'working'}
      loopLabel={loopChip?.label ?? null}
      loopColor={LOOP_TONE_COLOR[loopChip?.tone ?? 'muted']}
      onLoopTap={() => (loopSheetOpen = true)}
      onProviderTap={isCodex ? () => (limitsOpen = true) : undefined}
      onOpenPair={orqSession ? undefined : () => (pairOpen = true)}
      onOpenOrq={() => (orqOpen = true)}
      {orqArbiter}
      onOpenSession={onNavigateToChat}
      onOpenFile={(p) => void abrirArquivoCitado(p, null)}
      onOpenPeerChat={nested ? undefined : (peer) => (peerChat = peer)}
      onOpenGit={() => (gitOpen = true)}
      recarregarMotivo={avisoErr ? null : recarregarMotivo}
      onRecarregar={recarregar}
      recarregarBloqueado={currentState !== 'idle' || recarregando}
      onAbrirArquivo={nested ? undefined : (p) => void filesStore.abrir(p)}
      onCompactar={(sessionProvider === 'claude' || isCodex) && currentState !== 'dead'
        ? () => void composerRef?.preencherComando('compact') : undefined}
      onPassarBastao={nested ? undefined : passarBastaoDaqui}
      session={planSession}
      {planDetail}
      {planLoading}
      {planError}
    />
  </div>
  {/if}

  {#if visorAberto && arquivoAberto}
    <!-- O arquivo aberto (Task 11): cobre SÓ a área da conversa — a árvore continua viva e
         clicável no painel de 264px ao lado (mock 2, sem véu). Quem monta o FileViewer no
         desktop é este Chat; no celular é o próprio FilesPanel (Task 12). Clicar em outro
         arquivo troca o conteúdo sem fechar: o store muda selecionado e o FileViewer recebe o
         path novo. `data-arq-visor` é o marcador ESTÁVEL que o guard de captura do
         DesktopShell procura no Esc (B6): o overlay do board/canvas só fecha depois do visor. -->
    <div class="arq-visor" data-arq-visor>
      <FileViewer
        path={arquivoAberto}
        linha={filesStore.linha}
        diff={filesStore.diff}
        conteudo={filesStore.conteudo}
        loading={filesStore.loading}
        onEscopo={(e) => filesStore.trocarEscopo(e)}
        onFechar={fecharVisor}
        onSalvar={(t) => filesStore.salvar(arquivoAberto, t)}
        abas={filesStore.abas.map((a) => ({
          path: a.path,
          sujo: filesStore.rascunhos.has(a.path),
          falhou: filesStore.errosSalvar.has(a.path),
        }))}
        onAtivarAba={(p) => void filesStore.ativar(p)}
        onFecharAba={(p) => {
          // Lido ANTES de fechar, de propósito: ler o estado depois da chamada só funcionaria
          // enquanto `fecharAba` escrevesse a seleção antes do primeiro await, e um await novo
          // ali quebraria isto sem erro de compilação. Sem vizinha, o visor fecha pelo caminho
          // normal, que é quem devolve o foco pra quem abriu o arquivo.
          const eraUltima = filesStore.abas.length === 1 && filesStore.abas[0].path === p;
          void filesStore.fecharAba(p);
          if (eraUltima) fecharVisor();
        }}
        onTrocarAba={(passo) => { const p = filesStore.abaVizinha(passo); if (p) void filesStore.ativar(p); }}
        rascunho={filesStore.rascunhos.get(arquivoAberto) ?? null}
        onRascunho={(t) => filesStore.anotarRascunho(arquivoAberto, t)}
        erroSalvar={filesStore.errosSalvar.get(arquivoAberto) ?? null}
        salvando={filesStore.salvandoEm.has(arquivoAberto)}
      />
    </div>
  {/if}

  <PluginToasts toasts={pluginToasts} onDismiss={dismissPluginToast} />

  <!-- Underlay da conversa (B5 do parecer): MessageList, pílulas e dock ficam INERTES com o
       visor aberto — Tab não alcança controles escondidos sob o arquivo. O painel de contexto
       (árvore viva) e o próprio visor ficam FORA deste wrapper de propósito. -->
  <div class="chat-underlay" inert={visorAberto}>
  {#if stateEvent?.codex_buffering}
    <p class="codex-notice" role="status">{m.chat_codex_buffering()}</p>
  {/if}
  {#if loading}
    <!-- Entrando na sessao: skeleton shimmer (familia Respiracao) enquanto o /history carrega. -->
    <div class="chat-skeleton" aria-label={m.chat_carregando_historico()} aria-busy="true">
      <div class="sk-line sk-r" style="width:46%"></div>
      <div class="sk-line" style="width:82%"></div>
      <div class="sk-line" style="width:64%"></div>
      <div class="sk-line sk-r" style="width:38%"></div>
      <div class="sk-line" style="width:90%"></div>
      <div class="sk-line" style="width:55%"></div>
      {#if histRetentando}
        <!-- A 1a tentativa estourou o teto. Sem esta linha, a 2a rodada era mais esqueleto parado e
             quem olha nao tem como saber se o app desistiu. -->
        <p class="sk-aviso">{m.chat_historico_demorando()}</p>
      {/if}
    </div>
  {:else if kimiPreNascimento}
    <!-- Kimi pre-1o-prompt: NAO e erro — a sessao (id + wire.jsonl) so nasce no primeiro envio.
         O composer la embaixo segue usavel: e justamente ele que faz a sessao nascer (o /input vai
         por tmux, sem jsonl). O flip tracked do poll da lista dispara a carga normal. -->
    <div class="chat-error">
      <p class="chat-error-title">{m.chat_sem_transcript_kimi()}</p>
      <p class="chat-error-hint">{untrackedReason('kimi')}</p>
      <p class="chat-error-hint">{m.chat_envie_primeira_kimi()}</p>
      {#if pending.length}
        <!-- O eco pendente some da tela enquanto o hint substitui a MessageList — sem esta linha
             o 1o envio parecia engolido nos ~5s ate o poll da lista reportar o flip tracked. -->
        <p class="chat-error-hint">{m.chat_mensagem_enviada_kimi()}</p>
      {/if}
    </div>
  {:else if codexPreThread}
    <!-- Codex antes da thread: o composer NAO resolve (a entrada do Codex vai pelo app-server, que
         so existe com a thread aberta). Se a TUI esta num seletor, os botoes vem da LISTA — nao ha
         SSE aqui (o /events exige transcript, que so nasce com a thread), e a lista ja classifica
         esse pane. O terminal fica como plano B, pra pergunta que nao e um seletor (login). -->
    <!-- Contêiner PRÓPRIO: o `.chat-error` tem max-width de 380px, que é medida de frase de erro —
         o cartão com opções ficava espremido e fora de centro numa área larga. -->
    <div class="chat-error codex-pre">
      <p class="chat-error-title">{m.chat_sem_thread_codex()}</p>
      {#if textoProblema(codexEntrada?.problema)}
        <p class="chat-error-title">{textoProblema(codexEntrada?.problema)}</p>
      {/if}
      {#if codexWaitKey}
        <Spinner label={m.chat_codex_opening()} />
        <p class="chat-error-hint" aria-live="off">{m.chat_codex_wait_elapsed({ tempo: fmtDur(codexWaitMs) })}</p>
      {/if}
      {#if codexEntrada?.startup_steps?.length}
        <div class="codex-steps" role="log" aria-live="polite">
          <ol>
            {#each codexEntrada.startup_steps as step, index (index)}
              <li aria-current={index === codexEntrada.startup_steps.length - 1 && currentState === 'working' ? 'step' : undefined}>{step}</li>
            {/each}
          </ol>
        </div>
      {/if}
      {#if codexPayload}
        <!-- Cartão NATIVO, o mesmo do AskUserQuestion: aqui há uma pergunta e opções de verdade, e
             o OptionButtons cru é o fallback de picker raspado do pane — sem Cancelar, que ali só
             mandaria Esc e fecharia o seletor do Codex sem resolver nada. -->
        <AskQuestionCard open payload={codexPayload} escapes={false} {sessionName}
                         onSubmit={responderCodex} onClose={abrirTerminalReal} />
      {:else if !codexEntrada?.startup_steps?.length}
        <p class="chat-error-hint" role="status">{codexEntrada?.label || m.chat_sem_thread_codex_hint()}</p>
      {/if}
      <button class="chat-error-acao" onclick={abrirTerminalReal}>{m.chat_abrir_terminal_codex()}</button>
    </div>
  {:else if error}
    <div class="chat-error">
      {#if errorInfo.notFound}
        <p class="chat-error-title">{m.chat_nao_achei_transcript()}</p>
        <p class="chat-error-hint">{m.chat_transcript_trocado_1()}<code>/clear</code>{m.chat_transcript_trocado_2()}</p>
      {:else}
        <p class="chat-error-title">{m.chat_nao_carregou_historico()}</p>
        <p class="chat-error-hint">{error}</p>
      {/if}
      <div class="chat-error-actions">
        <button class="retry-btn" onclick={() => loadHistory()}>{m.lista_tentar_novamente()}</button>
        <button class="back-btn-inline" onclick={onBack}>{m.chat_voltar_sessoes()}</button>
      </div>
    </div>
  {:else}
    {#snippet chatPlans()}
      {#if !askOpen && askPayload?.provider === 'codex'}
        <button class="ghost-btn" onclick={() => { askOpen = true; }}>{m.ask_perguntas()}</button>
      {/if}
    {/snippet}
    <MessageList
      bind:this={listaRef}
      {events}
      onAbrirAgente={desktop ? abrirAgenteNoPainel : undefined}
      codex={sessionProvider === 'codex'}
      headless={sessionHeadless}
      plan={planControls}
      footer={chatPlans}
      {stateEvent}
      pending={pendingShown}
      {sessionName}
      {pluginServers}
      agentesRodando={runningAgents}
      onFimDoLocal={pedirMaisAntigos}
      {ancora}
      {dockH}
      {swapIds}
      preview={previewText}
      previewMd={previewMd}
      previewFull={previewFull}
      previewVivo={previewVivo}
      pensamento={pensamentoVivo}
      ferramenta={ferramentaViva}
      onSelectOption={handleSelect}
      onSubmitSelected={handleSubmitSelected}
      onCancel={handleInterrupt}
      askOpen={isWide && askOpen}
      askPayload={askPayload}
      askActive={askOpen && askPayload != null}
      onAnswer={handleAnswer}
      onAskClose={cancelAsk}
      onForward={(t) => (forwardText = t)}
      onRunCommand={!desktop ? runCommandFromMessage : undefined}
      onOpenSession={abrirRemetente}
      onOpenOrq={() => (orqOpen = true)}
      onDescartarFila={descartarFila}
      hiddenQueued={queuePanelShown ? (ev) => hiddenByQueuePanel(ev, queueList) : undefined}
    />
  {/if}

  {#if histGap && !loading && !error}
    <!-- A cauda carregou, o histórico antigo não. O chat segue utilizável; a falha aparece aqui
         (em vez de rolar pra cima e achar que a conversa começa no meio). Falha de rede convida a
         tocar; transcript trocado NÃO — buscar de novo daria o mesmo, então é só o aviso.
         --cp-tts-h (publicada no App.svelte): soma a altura da barra/pill de TTS quando ela está na
         tela, senão as três pills daqui ficam por baixo dela. -->
    {#if histGap === 'failed'}
      <button class="hist-pill" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`} onclick={() => loadOlderInBackground(histGen)}>
        {m.chat_historico_antigo()}
      </button>
    {:else}
      <div class="hist-pill" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`}>
        {m.chat_sem_historico_anterior()}
      </div>
    {/if}
  {/if}

  {#if tuiOverlay && !sessionHeadless && !mirrorOpen && !xtermOpen && !terminalPanelOpen}
    <!-- Aviso DESTACADO: ha um painel que SO da pra interagir pela TUI. Pulsa pra chamar atencao;
         tocar abre o espelho. Nao toma a tela (so um banner acima do dock). -->
    <button class="tui-pill" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`} onclick={abrirTerminalReal} aria-label={needsLogin ? m.chat_abrir_terminal_login() : m.chat_abrir_terminal_interagir()}>
      <span class="tui-pill-dot"></span>
      <span class="tui-pill-text">{needsLogin ? m.chat_precisa_login() : m.chat_interacao_tui()}</span>
    </button>
  {/if}

  <!-- Com o painel de contexto aberto o aviso vive LÁ (faixa acionável junto do resto do estado da
       sessão), e a pill flutuante daqui seria o mesmo recado duas vezes na mesma tela. -->
  {#if desktop && recarregarMotivo && !recargaDispensada && !avisoErr && !painelCtxAberto}
    <!-- O processo desta sessão está desatualizado (config da conta mudou depois de ele subir).
         Discreto e só enquanto há motivo: some sozinho depois do recarregar. -->
    <div class="recarga-pill" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`} role="status">
      <span class="recarga-pill-text">{m.recarregar_aviso_config()}</span>
      <button class="recarga-pill-btn" onclick={recarregar} disabled={currentState !== 'idle' || recarregando}
              title={currentState !== 'idle' ? m.modo_so_ociosa() : m.recarregar_sessao_detalhe()}>
        {m.recarregar_agora()}
      </button>
      <button class="recarga-pill-x" onclick={dispensarRecarga}
              aria-label={m.recarregar_dispensar()} title={m.recarregar_dispensar_detalhe()}>×</button>
    </div>
  {/if}

  {#if avisoErr}
    <!-- Recusa ao responder — opção do picker ou pergunta do stepper (409 do painel de terminal,
         sessão morta, tmux travado). No centro, acima do dock — é sobre o toque que acabou de
         acontecer, tem que estar no olho. -->
    <button class="aviso-err" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`} onclick={() => { clearTimeout(avisoErrTimer); avisoErr = ''; }}>
      {avisoErr}
    </button>
  {/if}

  {#if !desktop && awaitingCount > 0}
    <!-- Triage mobile (feature #4): pula pra proxima sessao aguardando resposta (wrap-around).
         Canto inferior direito (alcance do polegar) pra nao brigar com o tui-pill (centralizado)
         nem cobrir o composer/navbar. Some sozinha quando o contador zera (derived, sem cache). -->
    <button class="awaiting-pill" style:bottom={`calc(${dockH}px + 10px + var(--cp-tts-h, 0px))`} onclick={goNextAwaiting} aria-label={awaitingCount > 1 ? m.chat_aguardando_proxima({ n: awaitingCount }) : m.chat_aguardando_proxima_1({ n: awaitingCount })}>
      {m.chat_aguardando_pill({ n: awaitingCount })}
    </button>
  {/if}

  <div class="bottom-dock" bind:this={dockEl}>
    {#if !desktop && recarregarMotivo && !recargaDispensada && !avisoErr && currentState !== 'dead'}
      <!-- Celular: o aviso entra no fluxo, acima do campo, em vez de flutuar sobre a conversa. -->
      <div class="recarga-linha" role="status">
        <span class="recarga-linha-text">{m.recarregar_aviso_config()}</span>
        <button class="recarga-linha-btn" onclick={recarregar} disabled={currentState !== 'idle' || recarregando}
                title={currentState !== 'idle' ? m.modo_so_ociosa() : m.recarregar_sessao_detalhe()}>
          {m.recarregar_agora()}
        </button>
        <button class="recarga-linha-x" onclick={dispensarRecarga}
                aria-label={m.recarregar_dispensar()} title={m.recarregar_dispensar_detalhe()}>×</button>
      </div>
    {/if}
    {#if currentState === 'dead'}
      <div class="dead-footer">
        {#if !desktop && refRetomar}
          <!-- Celular: o rodapé do desenho, com Retomar (no nativo, a conversa fechada vira "Recentes"). -->
          <p class="dead-text dead-title">{m.chat_encerrada_titulo()}</p>
          <p class="dead-text">{m.chat_encerrada_texto()}</p>
          {#if retomarErro}<p class="dead-text dead-erro" role="alert">{retomarErro}</p>{/if}
          <div class="dead-acoes">
            <button class="dead-btn dead-btn--primario" onclick={() => retomar()} disabled={retomando}>
              {retomando ? m.comum_carregando() : m.chat_retomar()}
            </button>
            <button class="dead-btn" onclick={() => (retomarNoutra = true)} disabled={retomando}>{m.chat_retomar_noutra()}</button>
          </div>
        {:else}
          <p class="dead-text">{m.chat_sessao_encerrada()}</p>
        {/if}
        <button class="back-btn" onclick={onBack}>{'← '}{m.comum_voltar()}</button>
      </div>
    {:else if orqSession}
      <!-- Mesmo desenho do rodapé de sessão encerrada: o foco de teclado do resize
           já procura `.dead-footer .back-btn`, e aqui ele cai no botão do árbitro. -->
      <div class="dead-footer orq-footer">
        <p class="dead-text">{m.orq_row_badge()}</p>
        <div class="orq-footer-btns">
          <button class="back-btn" disabled={!orqArbiter}
                  onclick={() => { if (orqArbiter) onNavigateToChat(orqArbiter); }}>{m.orq_talk_to_arbiter()}</button>
          {#if !filesInContext && orqServer}
            <!-- Sem o painel lateral (celular, 820–1280 px, recolhido) o retrato abre em folha. -->
            <button class="back-btn" onclick={() => (orqPanelOpen = true)}>{m.orq_tab_title()}</button>
          {/if}
        </div>
      </div>
    {:else if soLeituraPar}
      <div class="dead-footer">
        <p class="dead-text">{m.native_par_so_leitura()}</p>
      </div>
    {:else}
      <!-- `!codexPreThread`: sem thread o /events 404a por definição, e a faixa acusava o servidor
           de recusar uma sessão que só ainda não começou — em cima do cartão que resolve isso. -->
      {#if sseRecusado && !codexPreThread}
        <div class="sse-recusado" role="status">
          <span>{m.chat_sse_recusado()}</span>
          <button type="button" class="sse-retry" onclick={connectSSE}>{m.chat_sse_tentar()}</button>
        </div>
      {/if}
      {#if faixaProblema}
        {@const bloqueado = stateEvent?.problema === 'codex_prompt_bloqueado'}
        <div class="faixa-problema" class:alerta={bloqueado} role={bloqueado ? 'alert' : 'status'}>
          <span class="faixa-problema-texto" title={faixaProblema}>
            {faixaProblema}
            {#if bloqueado && sessionHeadless}<span class="faixa-problema-dica">{m.chat_problema_hook_dica()}</span>{/if}
          </span>
          {#if (stateEvent?.problema === 'codex_sem_conexao' || bloqueado) && sessionHeadless}
            <button type="button" class="sse-retry" disabled={recarregando} onclick={reiniciarCodex}>
              {recarregando ? m.chat_problema_reiniciando() : m.chat_problema_reiniciar()}
            </button>
          {/if}
          <button type="button" class="faixa-problema-fechar" aria-label={m.chat_problema_dispensar()}
                  onclick={() => (problemaDispensado = problemaChave)}>×</button>
        </div>
      {/if}
      {#if modsVisiveis}
        {#if modsItem}
          <!-- Só no celular, numa linha própria acima dos mods: ao lado da faixa, o botão a estreitava e quebrava os
               textos dos mods. Desliga a mesma preferência do menu "⋯", que continua sendo o caminho para ligar. -->
          <div class="mods-ocultar"><PluginHide onHide={() => (modsCelular.ligado = false)} /></div>
        {/if}
        {#if pluginActivePane}
          <PluginPane pane={pluginActivePane} tabs={pluginPanes} onPress={pressPlugin} onClose={closePlugin} onShow={showPlugin}
                      onInput={pluginSource === 'surface' ? inputPlugin : undefined} />
        {/if}
        <PluginBand tree={pluginBand} columns={pluginColumns} onPress={pressPlugin}
                    onInput={pluginSource === 'surface' ? inputPlugin : undefined} notice={pluginNotice} />
      {/if}
      <!-- Fora do `modsVisiveis`: as filhas ligadas não são mod, esconder os mods não as esconde. -->
      <LinkedChildrenBand serverId={chatServerId} {sessionName} sessions={allSessions} />
      <!-- Composer SEMPRE visivel (exceto sessao morta). Antes ele sumia em awaiting_input e,
           se as opcoes nao fossem parseadas, o usuario ficava sem input E sem botoes = preso.
           Os OptionButtons continuam aparecendo na lista; o composer fica como saida garantida. -->
      <Composer
        bind:this={composerRef}
        {sessionName}
        {sessionJsonl}
        bind:inputText={composerText}
        estreito={colunaEstreita}
        sessionState={currentState}
        sugestao={composerText ? '' : sugestao}
        status={status}
        {lastCache}
        stats={statsEvent}
        onSend={handleSend}
        onSteer={sessionProvider === 'kimi' || sessionProvider === 'codex' || (sessionProvider === 'claude' && !desktop) || sessionHeadless ? steerAgora : undefined}
        headless={sessionHeadless}
        codexMode={stateEvent?.codex_mode}
        claudePermissionMode={stateEvent?.claude_permission_mode}
        claudePreviousNonPlan={stateEvent?.claude_previous_non_plan}
        {filaCount}
        onCommand={handleCommand}
        onInterrupt={handleInterrupt}
        onOpenGit={() => (gitOpen = true)}
        onOpenUsage={() => (usageOpen = true)}
        onOpenPreview={() => (previewOpen = true)}
        provider={sessionProvider}
        engine={sessionEngine}
        {pairPeers}
        {pairedState}
        onOpenPair={() => (pairOpen = true)}
        onOpenOrq={() => (orqOpen = true)}
        {sendToPair}
        onToggleSendToPair={() => (sendToPair = !sendToPair)}
        shellsRodando={activity.runningShells}
        codexCommandsLabel={desktop ? undefined : codexCommandsLabel}
        onOpenActivity={() => (desktop ? (ctxPanel.aba = 'atividade') : (activityOpen = true))}
        sessionCwd={sessaoAtual?.cwd ?? null}
        sessionBranch={sessaoAtual?.branch ?? null}
        accountLabel={desktop ? null : contaChip?.label ?? null}
        accountPct={contaPior?.janela.pct ?? null}
        accountWindow={contaPior?.janela.rotulo ?? null}
        onOpenAccounts={() => (accountsOpen = true)}
        queueEditing={queueEdit !== null}
        {queueEditRefs}
        {queueBusy}
        onQueueEditSubmit={submitQueueEdit}
        onQueueEditCancel={cancelQueueEdit}
      >
        {#snippet queuePanel()}
          {#if queuePanelShown}
            <QueuePanel panel={queueList} editingId={queueEdit?.entryId ?? null} busy={queueBusy}
                        onEdit={startQueueEdit} onCancelEdit={cancelQueueEdit}
                        onSteer={steerQueued} onRemove={removeQueued} onReorder={reorderQueued}
                        stalled={stateEvent?.problema === DELIVERY_STALLED} reopening={recarregando}
                        onReopen={soLeituraPar ? undefined : reiniciarCodex} />
          {/if}
        {/snippet}
      </Composer>
    {/if}
  </div>
  </div>

  <SessionSwitcherSheet
    open={switcherOpen}
    sessions={allSessions}
    currentName={sessionName}
    onPick={pickSession}
    onNew={startNew}
    onClose={() => (switcherOpen = false)}
  />

  <CreateSessionSheet
    open={createOpen}
    servers={listServers()}
    offline={servidoresOffline}
    latencias={sessionsStore.latencias}
    onClose={() => (createOpen = false)}
    onCreate={handleCreate}
    onOpenSession={onNavigateToChat}
    bastao={bastaoAlvo}
  />

  <ForwardSheet
    open={forwardText != null}
    text={forwardText ?? ''}
    fromSession={sessionName}
    onClose={() => (forwardText = null)}
  />

  <OrquestracaoSheet
    open={orqOpen}
    {sessionName}
    sessoes={allSessions}
    onClose={() => (orqOpen = false)}
  />

  {#if orqSession && orqServer}
    <OrqPanelSheet
      open={orqPanelOpen && !filesInContext}
      onClose={() => (orqPanelOpen = false)}
      server={orqServer}
      {sessionName}
      arbiter={orqArbiter}
      onOpenSession={onNavigateToChat}
      onOpenFile={(p) => void abrirArquivoCitado(p, null)}
    />
  {/if}

  <PairSheet
    open={pairOpen}
    {sessionName}
    {pairPeers}
    onClose={() => (pairOpen = false)}
    onChanged={loadSessionsForNav}
    onOpenSplit={onOpenSplit
      ? (peer) => { pairOpen = false; onOpenSplit?.(peer); }
      : undefined}
    onOpenPeerChat={nested ? undefined : (peer) => { pairOpen = false; peerChat = peer; }}
  />

  <!-- Sessão do par por cima desta, inteira (transcript + composer). Mora aqui, no Chat, porque é o
       arquivo que as DUAS views usam — sai de graça no celular e no desktop. -->
  {#if !nested}
    <PairChatModal name={peerChat} {desktop} onClose={() => (peerChat = null)}
                   onNavigateToChat={onNavigateToChat} />
  {/if}

  <UsageSheet open={usageOpen} {status} onClose={() => (usageOpen = false)} stats={statsEvent} {lastCache} title={sessionName} conta={desktop ? null : contaChip} limited={stateEvent?.limited ?? false} limitReset={stateEvent?.limit_reset ?? null} />
  <BtwSheet open={btwOpen} {sessionName} pergunta={btwPergunta} onClose={() => (btwOpen = false)} />

  <Git open={gitOpen} {sessionName} {desktop} {filesInContext} initialTab={gitInitialTab} onClose={() => { gitOpen = false; gitInitialTab = 'changes'; }}
       {events} {histGap} cwd={planSession?.cwd ?? null} />

  <RunSheet open={runOpen} {sessionName} onClose={() => (runOpen = false)} onRunningChange={(r) => (runRunning = r)} />
  {#if !desktop && !janela.atual}
    <!-- Citar trecho: só na vista do celular; a bandeja mora no Composer, pela mesma chave. -->
    <CiteSelectionPill draftKey={contextRefsKey(sessionServer()?.id, sessionName)} />
    <CiteReplyDialog onFinish={finishCite} />
  {/if}
  {#if !desktop}
    <AccountsSheet open={accountsOpen} onClose={() => (accountsOpen = false)} {sessionName}
                   serverKey={chatServerId ?? ''}
                   activeAccount={allSessions.find((s) => s.name === sessionName)?.conta ?? null}
                   onSwitch={contaTrocavel ? pedirTrocaConta : undefined}
                   blocked={!modoLivre || trocandoConta}
                   onInterrupt={currentState === 'working' ? handleInterrupt : undefined}
                   engineAccounts={sessionEngine ? contasMotor : null} activeEngineAccount={contaMotorAtiva}
                   engineWarning={sessionEngine ? avisoContasMotor : null}
                   onSwitchEngineAccount={sessionEngine ? (a) => (contaMotorAlvo = a) : undefined}
                   onOpenSettings={() => abrirConfig('contas', chatServerId ?? null)} />
  {/if}
  {#if !desktop}
    <AccountsSheet open={retomarNoutra} onClose={() => (retomarNoutra = false)} {sessionName}
                   serverKey={chatServerId ?? ''} activeAccount={ultimaInfo?.conta ?? null} blocked={false}
                   pickOnly onPick={(dir) => retomar(dir)} />
  {/if}
  <MoreSheet open={moreOpen} onClose={() => (moreOpen = false)}
             shortcuts={customShortcuts} onShortcut={triggerShortcut}
             projectName={projectShortcuts?.name} projectError={projectShortcutsErr}
             projectKey={projectShortcuts?.key} {sessionName} hangarOf={tileHangar} sessionTerminal={tileSessionTerminal}
             onEditShortcuts={() => abrirConfig('atalhos', null, sessionName)}
             onRun={orqSession ? undefined : () => (runOpen = true)} {runRunning}
             onActivity={(hasActivity || !!planName) ? () => (activityOpen = true) : undefined}
             onAttachments={() => (anexosOpen = true)}
             onBastao={passarBastaoDaqui}
             onTrocarConta={contaTrocavel ? pedirTrocaConta : undefined}
             contaBloqueada={!modoLivre || trocandoConta}
             onShare={isActiveInvite() ? undefined : () => (shareOpen = true)}
             onTrocarModo={modoTrocavel ? trocarModo : undefined}
             modoDestinoTerminal={sessionHeadless}
             modoBloqueado={!modoLivre || trocandoModo}
             onRecarregar={recarregavel ? recarregar : undefined}
             recarregarBloqueado={currentState !== 'idle' || recarregando}
             onAlternarMods={modsItem ? () => (modsCelular.ligado = !modsCelular.ligado) : undefined}
             modsLigado={modsCelular.ligado} modsPaineis={modsItem?.paineis ?? 0}
             {activityRunning} {activityBadge} />
  <ShareSessionSheet open={shareOpen} name={sessionName} serverId={chatServerId} onClose={() => (shareOpen = false)} />
  <ConfirmSheet open={revealOthers.length > 0}
                title={m.session_show_group_title()}
                message={`${m.session_show_group_body()} ${revealOthers.map((r) => (r.serverId === chatServerId ? r.name : `${r.name} · ${r.serverLabel}`)).join(', ')}`}
                confirmLabel={m.session_show_others({ n: revealOthers.length })}
                cancelLabel={m.session_show_only_this()}
                onConfirm={() => void showRevealOthers()} onClose={() => (revealOthers = [])} />
  <ConfirmSheet open={confirmaModo}
                title={sessionHeadless ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal()}
                message={sessionHeadless ? m.modo_confirmar_terminal_msg() : m.modo_confirmar_sem_terminal_msg()}
                confirmLabel={sessionHeadless ? m.modo_abrir_no_terminal() : m.modo_continuar_sem_terminal()}
                onConfirm={executarTrocaModo} onClose={() => (confirmaModo = false)} />
  <ConfirmSheet open={contaAlvo !== null}
                title={m.conta_confirmar_titulo({ conta: contaMostrada?.label ?? '' })}
                message={contaMostrada?.low && contaMostrada.pct !== null
                  ? `${m.conta_confirmar_acabando({ conta: contaMostrada.label, pct: String(Math.round(contaMostrada.pct)) })} ${m.conta_confirmar_msg({ conta: contaMostrada.label })}`
                  : m.conta_confirmar_msg({ conta: contaMostrada?.label ?? '' })}
                confirmLabel={m.conta_confirmar_titulo({ conta: contaMostrada?.label ?? '' })}
                onConfirm={executarTrocaConta} onClose={() => (contaAlvo = null)} />
  <ConfirmSheet open={contaMotorAlvo !== null}
                title={m.conta_confirmar_titulo({ conta: contaMotorAlvo?.label || contaMotorAlvo?.email || '' })}
                message={m.conta_confirmar_msg({ conta: contaMotorAlvo?.label || contaMotorAlvo?.email || '' })}
                confirmLabel={m.conta_confirmar_titulo({ conta: contaMotorAlvo?.label || contaMotorAlvo?.email || '' })}
                onConfirm={executarTrocaContaMotor} onClose={() => (contaMotorAlvo = null)} />
  <ConfirmSheet open={pendingShortcut !== null}
                title={pendingShortcut?.label ?? ''}
                message={pendingShortcut?.type === 'shell' ? pendingShortcut.command : pendingShortcut?.text ?? null}
                onConfirm={() => { const s = pendingShortcut; pendingShortcut = null; if (s) void runShortcut(s, true); }}
                onClose={() => (pendingShortcut = null)} />
  <AttachmentsSheet open={anexosOpen} {sessionName} onClose={() => (anexosOpen = false)}
                    onUsarNoDitado={usarAnexoNoDitado} />

  <CodexLimitsSheet open={limitsOpen} {sessionName} onClose={() => (limitsOpen = false)} />

  <PreviewSheet open={previewOpen} {sessionName} onClose={() => (previewOpen = false)} />

  <ActivitySheet open={activityOpen} {activity} {sessionName} onClose={() => (activityOpen = false)}
    showPlan={!desktop} session={planSession} codex={isCodex} {planDetail} {planLoading} {planError} processos={shellsVivos}
    commands={desktop ? [] : codexCommands} {commandOutput} readOnly={soLeituraPar}
    nativeSubs={isCodex ? liveSubagentRuns : undefined} nativeStates={stateEvent?.codex_subagents}
    nativeReady={!isCodex || subagentsLoaded} nativeError={subagentReadError} onRetryNative={() => (subagentRetry += 1)} />

  <TerminalMirror open={mirrorOpen} {sessionName} onClose={closeMirror} />
  <TerminalMobile open={xtermOpen} {sessionName} headless={sessionHeadless} onClose={() => (xtermOpen = false)} />

  {#if !isWide}
    <AskQuestionSheet
      open={askOpen}
      payload={askPayload}
      onSubmit={handleAnswer}
      onClose={closeAsk}
      onCancel={cancelAsk}
      onFallback={openMirror}
      {sessionName}
    />
  {/if}
</div>

<style>
  .codex-notice {
    margin: 0; padding: var(--space-2) var(--space-4);
    color: var(--text-secondary); font-size: var(--text-sm); line-height: 1.5;
    border-bottom: 1px solid var(--border-default);
  }
  /* Underlay da conversa (B5): envolve MessageList + pills + dock pra ficar `inert` com o
     visor aberto. Repete o flex column do pai — sem isto o skeleton/MessageList (flex:1)
     perderia a altura e a coluna colapsaria. Nenhum estilo proprio: so o percurso de teclado. */
  .chat-underlay {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .chat-screen {
    display: flex;
    flex-direction: column;
    height: 100vh;          /* fallback; o JS (fit) sobrescreve com visualViewport.height no teclado */
    overflow: hidden;
    position: relative;
    top: 0;
    background: var(--bg-base);  /* backing solido: a layer nunca renderiza preto no glitch do iOS */
    /* Higiene de stacking; reforço de baixo risco. isolation NAO cria containing block pros sheets
       position:fixed (filhos da .chat-screen) — ao contrário de transform/contain/will-change/filter,
       que clipariam os sheets. NÃO reintroduzir transform aqui (top relativo = sem layer, sem preto). */
    isolation: isolate;
  }

  /* Desktop: a tela acompanha a PANE (.pane/.board-overlay, ambos height:100% do .desktop-main
     ou de um wrapper que encolhe com o TerminalPanel aberto no rodape), nao a viewport inteira -
     100vh vazava por baixo do painel de terminal e escondia o composer atras dele. Sem teclado
     virtual em desktop, o fit acima (nested || desktop) nem roda pra sobrescrever isto. */
  .chat-screen.desktop { height: 100%; }

  /* Pane do split é um card de vidro (DesktopShell pinta --glass-panel): o backing sólido aqui
     taparia a foto. O glitch do iOS que pede o sólido é mobile — este modo é desktop-only. */
  .chat-screen.split-pane { background: transparent; }

  /* Navbar overlay colado no topo (nao descola): a lista rola POR BAIXO via --nav-h. pointer-events
     deixa o fade transparente passar o toque pro conteudo; a navbar reativa. */
  .navbar-mount {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    z-index: 20;
    pointer-events: none;
  }
  .navbar-mount > :global(.navbar) {
    pointer-events: auto;
  }

  /* Aba fina do split (substitui a NavBar no pane estreito). No fluxo do .chat-screen, acima do
     underlay — sem fundo próprio: quem pinta o vidro é o card do pane (DesktopShell). */
  .split-tab {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    flex-shrink: 0;
    border-bottom: 1px solid var(--border-subtle);
  }
  .split-tab-dot { width: 7px; height: 7px; border-radius: 50%; flex-shrink: 0; }
  .split-tab-nome {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .split-tab-fechar {
    margin-left: auto;
    width: 22px;
    height: 22px;
    /* vence o piso global de 44px de button (app.css) — senão a aba "fina" estufa pra 56px */
    min-width: 0;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-secondary);
    font-size: 15px;
    line-height: 1;
    cursor: pointer;
  }
  .split-tab-fechar:hover { color: var(--text-primary); background: var(--bg-hover); }

  /* Desktop LARGO com painel de contexto: a NavBar some — info (estado/repo/modelo/limites) e
     acoes (terminal/rodar/anexos/atividade) ja migram pro DesktopSessionContext. Mesma breakpoint
     do painel (1280px): ele so existe la, entao nunca fica um sem o outro. A altura medida cai
     pra 0 via ResizeObserver e a lista sobe junto (--nav-h). */
  @media (min-width: 1280px) {
    .chat-screen.with-context .navbar-mount { display: none; }
  }

  .chat-error {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-4);
    padding-top: var(--nav-h, 56px);
    /* O composer e as pílulas acima dele ficam POR CIMA desta área: sem descontá-los, o fim do
       conteúdo (as opções do cartão do Codex) caía atrás do composer, sem como rolar até lá. */
    padding-bottom: calc(var(--cp-dock-h, 150px) + var(--cp-tts-h, 0px) + 56px);
    overflow-y: auto;
  }
  /* Centro com margem automática, não justify-content: quando o conteúdo passa da altura, a margem
     vira zero e o topo continua alcançável pelo scroll (center cortaria o começo). */
  .chat-error > :global(:first-child) { margin-top: auto; }
  .chat-error > :global(:last-child) { margin-bottom: auto; }
  /* Com a área rolando, o flex achataria a lista de passos (que tem scroll próprio) até sumir. */
  .chat-error > :global(*) { flex-shrink: 0; }

  /* Vence o teto de 380px do `.chat-error` por especificidade (duas classes contra uma): aqui o
     conteúdo é um cartão de escolha, e ele acompanha a largura disponível até o teto do cartão. */
  .chat-error.codex-pre {
    max-width: 640px;
    width: 100%;
    padding-inline: var(--space-4);
    box-sizing: border-box;
  }
  .chat-error.codex-pre :global(.ask-card) {
    width: 100%;
    max-width: none;
  }
  .codex-steps {
    max-height: 40vh;
    overflow-y: auto;
    text-align: start;
    color: var(--text-muted);
  }
  .codex-steps ol {
    display: grid;
    gap: var(--space-2);
    padding-inline-start: var(--space-6);
    margin: 0;
  }
  .codex-steps [aria-current="step"] {
    color: var(--text-primary);
    font-weight: 600;
  }

  /* Skeleton de boot (no lugar do splash): linhas shimmer ocupando a area do chat. */
  .chat-skeleton {
    flex: 1;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: var(--space-3);
    padding: var(--space-6) var(--space-5);
    max-width: 600px;
    width: 100%;
    margin: 0 auto;
    overflow: hidden;
  }
  .sk-line {
    height: 16px;
    border-radius: 8px;
    align-self: flex-start;
    background: linear-gradient(90deg, var(--bg-elevated) 0%, var(--bg-hover) 40%, var(--accent-dim) 50%, var(--bg-hover) 60%, var(--bg-elevated) 100%);
    background-size: 220% 100%;
    animation: sk-shim 1.6s linear infinite;
  }
  .sk-line.sk-r { align-self: flex-end; }   /* algumas linhas "do usuario" a direita */
  /* Aviso da 2a tentativa: transparente de proposito — quem carrega o material e a tela (ver a
     regra de transparencia no CLAUDE.md); aqui e so texto por cima. */
  .sk-aviso {
    align-self: center;
    margin: var(--space-3) 0 0;
    font-size: 13px;
    color: var(--text-dim);
  }
  @keyframes sk-shim {
    0%   { background-position: 140% 0; }
    100% { background-position: -140% 0; }
  }

  .chat-error {
    max-width: 380px;
    margin: 0 auto;
    padding-left: var(--space-5);
    padding-right: var(--space-5);
  }
  .chat-error-title {
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--text-primary);
    text-align: center;
  }
  .chat-error-hint {
    font-size: var(--text-sm);
    color: var(--text-secondary);
    text-align: center;
    line-height: 1.5;
  }
  .chat-error-acao {
    margin-top: 4px;
    padding: 8px 16px;
    border: 1px solid var(--accent);
    border-radius: 999px;
    background: transparent;
    color: var(--accent);
    font: inherit;
    font-size: var(--text-sm);
    cursor: pointer;
  }
  .chat-error-hint code {
    font-family: var(--font-mono);
    font-size: 0.85em;
    background: var(--bg-elevated);
    padding: 1px 5px;
    border-radius: var(--radius-sm);
  }
  .chat-error-actions {
    display: flex;
    gap: var(--space-3);
    flex-wrap: wrap;
    justify-content: center;
  }

  .retry-btn {
    height: 44px;
    padding: 0 var(--space-5);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    background: var(--accent);
    color: #fff;
    font-size: var(--text-sm);
    font-weight: 500;
  }
  .back-btn-inline {
    height: 44px;
    padding: 0 var(--space-5);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    color: var(--text-secondary);
    font-size: var(--text-sm);
  }

  /* Bottom dock: statusline bar + composer (or dead footer). Flex child normal. */
  .bottom-dock {
    position: absolute;
    bottom: 0;
    left: 0;
    right: 0;
    z-index: 20;
  }

  /* Wrapper do portal: sem caixa própria, pra o painel ser o item flex da coluna do shell. Sem
     destino ainda (o slot do shell não montou), some — nunca aparece solto no meio da conversa. */
  .ctx-portal { display: contents; }
  .ctx-portal.sem-destino { display: none; }

  /* O painel contextual é um card FLUTUANTE (position:absolute, DesktopSessionContext.svelte:279),
     então quem abre espaço pra ele é aqui — e a reserva tem que valer na MESMA faixa em que ele
     existe: 1280px (abaixo disso ele é display:none, DesktopSessionContext.svelte:656). Enquanto a
     reserva morava dentro do `@media (min-width: 1900px)`, todo monitor entre 1280 e 1899 montava o
     painel sem reservar nada: o dock ia de ponta a ponta e, com z 20 contra os 17 do painel, passava
     POR CIMA dele, comendo o rodapé (LIMITES/REPOSITÓRIO). */
  @media (min-width: 1280px) {
    /* O painel lateral ocupa espaço real de leitura. Reservamos essa faixa no próprio scroller,
       então a coluna continua centrada no espaço restante quando a sidebar abre/fecha, em vez de
       ficar presa a uma margem direita fixa que desloca o chat em larguras intermediárias. */
    /* ZERO desde que o painel virou coluna do DesktopShell: ele não fica mais por cima da
       conversa, então não há faixa a reservar aqui — quem tira a largura dele do chat é o flex do
       shell. A variável fica (em vez de apagar as regras que a usam) porque é ela que carrega a
       ideia de "faixa coberta à direita": voltando a existir uma, é só ela que muda. */
    .chat-screen.with-context { --ctx-w: 0px; }

    /* A coluna vive no ESPAÇO LIVRE entre a sidebar e o painel de contexto — começa onde a
       sidebar termina (o .chat-screen JÁ começa depois dela, quem reserva a faixa é o
       DesktopShell) e termina onde o painel começa. O centro dela é o centro desse espaço, e
       ELE SE MOVE quando o painel redimensiona: o recuo-esq é zero de propósito, o texto
       acompanha a divisória em vez de flutuar num vão (decisão do usuário, 16/08/2026 — a
       Task 17 tornou o painel arrastável e o centro-fixo-na-janela gastava ctx-nav px de vão
       à esquerda).
       O CENTRO FIXO NA JANELA morreu aqui. Ele existia porque, com o painel FIXO, o texto
       pulava de lugar a cada toggle de sidebar/painel (medido 10/08/2026: coluna em 0→1016
       numa janela de 1280, texto colado na borda esquerda com a faixa do painel vazia à
       direita). A regra nova aceita o deslocamento do texto quando a faixa muda — o preço é
       o usuário escolheu — mas NÃO pode trazer aquele caso de volta: com a sidebar em trilho
       e recuo-esq zero, a coluna enche a faixa e encosta na borda (folga 0) quando a faixa é
       menor que o max-width — é a MESMA forma do incidente. O max-width + margin auto dão a
       simetria quando há folga; sem folga, a coluna ocupa o que tem (simetria cede antes da
       legibilidade, decisão do usuário). */
    .chat-screen.desktop {
      --recuo-esq: 0px;
      --recuo-dir: var(--ctx-w, 0px);
    }
    .chat-screen.desktop :global(.message-list) {
      box-sizing: border-box;
      /* O respiro lateral era efeito colateral da faixa que o painel de contexto ocupava aqui
         dentro; com ele virando coluna do shell, o texto passou a encostar nas duas bordas.
         A folga agora é explícita, e continua somando ao recuo — quem centraliza segue sendo o
         `margin-inline: auto` da .messages-inner. */
      padding-left: calc(var(--recuo-esq) + var(--space-4));
      padding-right: calc(var(--recuo-dir) + var(--space-4));
    }
    .chat-screen.desktop .bottom-dock {
      left: var(--recuo-esq);
      right: var(--recuo-dir);
    }
    .chat-screen.with-context :global(.messages-inner) {
      /* A escala de largura (Aparencia -> Texto da conversa) entra aqui tambem: sem ela, abrir o
         painel de contexto ignorava a escolha do usuario e a coluna voltava ao teto cheio — o
         slider parecia nao funcionar justamente na tela mais larga, que e onde ele mais importa. */
      max-width: min(calc(min(1200px, 100%) * var(--cp-width-scale, 1)), 100%);
      margin-inline: auto;
    }
    /* (o `right` do dock agora vem do bloco de centro fixo acima, junto com o `left`) */
    /* MESMA fórmula da .messages-inner (teto × escala), não um número próprio: com teto fixo
       (1220px), bastava a coluna escalada passar dele pra bordas de texto e composer descolarem —
       texto colado na esquerda com o composer centrado (relatado 18/08/2026, modo abas + painel). */
    .chat-screen.with-context .bottom-dock :global(.composer-card) {
      max-width: min(calc(min(1200px, 100%) * var(--cp-width-scale, 1)), 100%);
    }
    .chat-screen.with-context .chat-skeleton,
    .chat-screen.with-context .chat-error { transform: translateX(calc(var(--ctx-w) / -2)); }
  }

  /* A largura do painel agora é arrastável e guardada (ctxPanel.largura, Task 17): os degraus
     fixos que existiam aqui (300px/340px em telas grandes) foram movidos pro default do store
     (larguraDefault) — o usuário arrasta por cima e a escolha dele manda. */
  /* Com o painel aberto o teto do texto também sobe por degraus: numa Full HD o 1200 fixo deixava
     ~225px de vazio de cada lado. Medido em 1920: 1440 usa o espaço e ainda sobra respiro. */
  /* Os dois degraus abaixo NASCERAM sem a escala de largura, e sao mais especificos que a regra que a
     aplica — entao acima de 1600px o slider "Largura da coluna" nao fazia nada: medido em 2200px de
     janela, 60 e 150 davam os mesmos 1440px. Mesma forma das outras: a escala multiplica o que a
     coluna teria (o menor entre o degrau e o espaco), limitada ao espaco real. */
  @media (min-width: 1600px) {
    .chat-screen.with-context :global(.messages-inner),
    .chat-screen.with-context .bottom-dock :global(.composer-card) { max-width: min(calc(min(1320px, 100%) * var(--cp-width-scale, 1)), 100%); }
  }
  @media (min-width: 1900px) {
    .chat-screen.with-context :global(.messages-inner),
    .chat-screen.with-context .bottom-dock :global(.composer-card) { max-width: min(calc(min(1440px, 100%) * var(--cp-width-scale, 1)), 100%); }
  }

  /* Coluna estreita (navegador embutido, painel de contexto largo, pane de split): a conversa é
     uma tela de celular dentro de uma janela larga. Os degraus de largura e o corpo de 17px vêm de
     media queries dos FILHOS, que medem a janela — desfeitos aqui, onde se sabe a largura da
     coluna. Fica no fim do arquivo e com um seletor a mais de propósito: precisa vencer os degraus
     de 1600/1900 acima. O composer tem caminho próprio (prop `estreito`). */
  .chat-screen.desktop.coluna-estreita :global(.messages-inner) {
    max-width: 600px;
    padding-inline: var(--space-4);
  }
  .chat-screen.desktop.coluna-estreita :global(.prose) {
    font-size: calc(var(--text-base) * var(--cp-text-scale, 1));
    line-height: calc(1.6 * var(--cp-lh-scale, 1));
  }

  /* Aviso flutuante "interação só pela TUI": acima do dock (bottom = altura do dock + gap, via JS).
     Pulsa pra chamar atenção; centralizado. z acima do dock. */
  .tui-pill {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    z-index: 21;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    max-width: calc(100% - var(--space-6));
    padding: var(--space-2) var(--space-4);
    border: 1px solid var(--accent);
    border-radius: var(--radius-full, 999px);
    background: var(--bg-elevated, var(--bg-base));
    color: var(--text-primary);
    font-size: var(--text-sm);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
    animation: tui-pulse 1.6s ease-in-out infinite;
    -webkit-tap-highlight-color: transparent;
  }
  .tui-pill:active { background: var(--bg-hover); }
  .tui-pill-dot {
    width: 8px; height: 8px; flex-shrink: 0;
    border-radius: 50%;
    background: var(--accent);
  }
  .tui-pill-text { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  @keyframes tui-pulse {
    0%, 100% { box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35), 0 0 0 0 var(--accent); }
    50%      { box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35), 0 0 0 4px transparent; }
  }
  @media (prefers-reduced-motion: reduce) {
    .tui-pill { animation: none; }
  }

  /* Pilula de triage "N aguardando" (mobile, feature #4): FAB no canto inferior direito, acima do
     dock, alcance de polegar. Sem pulso (nao e alerta de bloqueio como o tui-pill, e uma acao
     disponivel) — cor de destaque so pra chamar atencao sem ansiedade visual. */
  .awaiting-pill {
    position: absolute;
    right: var(--space-4);
    z-index: 21;
    padding: var(--space-2) var(--space-4);
    border: none;
    border-radius: var(--radius-full, 999px);
    background: var(--accent);
    color: #fff;
    font-size: var(--text-sm);
    font-weight: 600;
    white-space: nowrap;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
    -webkit-tap-highlight-color: transparent;
  }
  .awaiting-pill:active { opacity: 0.85; }

  /* Aviso de carga de fundo falhada: mesma familia do awaiting-pill (acima do dock), a ESQUERDA
     pra nao brigar com ele (direita) nem com o tui-pill (centro). Discreto de proposito — nao e
     bloqueio, e informacao: falta historico antigo. */
  .hist-pill {
    position: absolute;
    left: var(--space-4);
    z-index: 21;
    max-width: calc(100% - var(--space-8));
    padding: var(--space-2) var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-full, 999px);
    background: var(--bg-elevated, var(--bg-base));
    color: var(--text-secondary);
    font-size: var(--text-xs);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
    -webkit-tap-highlight-color: transparent;
  }
  .hist-pill:active { background: var(--bg-hover); }


  /* O arquivo aberto (Task 11): cobre SÓ a área da conversa — da navbar ao rodapé, do começo
     do chat até o painel de contexto (--ctx-w). A árvore do painel continua viva e clicável ao
     lado (mock 2, sem véu). left: 0 de propósito: o .chat-screen JÁ começa depois da sidebar
     (quem reserva a faixa dela é o DesktopShell), então reservar de novo a faixa da esquerda
     empurraria o visor 282px para dentro e espremeria o diff (medido ao vivo: 612px em vez de
     ~894px). --surface-card:
     caixa de leitura (mesmo token do board/plano), que entra no véu do papel de parede em vez
     de virar retângulo chapado — o visor é superfície grande sobre a foto. z 30: acima do dock
     (20) e das pills (21-22), abaixo dos sheets (100). Sem border-left: a sidebar já tem
     border-right (mesma régua do DesktopShell). */
  .arq-visor {
    position: absolute;
    top: var(--nav-h, 0px);
    bottom: 0;
    left: 0;
    right: var(--ctx-w, 264px);
    z-index: 30;
    display: flex;
    flex-direction: column;
    background: var(--surface-card);
  }
  /* O painel de contexto é display:none abaixo de 1280px — o visor some junto (mesma régua),
     senao o arquivo ficaria cobrindo a navbar num desktop estreito. */
  @media (max-width: 1279px) {
    .arq-visor { display: none; }
  }

  /* Recusa ao responder (opção ou pergunta): mesma família das pílulas acima, centrada como o tui-pill (é
     sobre o toque que acabou de acontecer) e em tom de aviso. `--surface-raised` e não
     `--bg-elevated` cru: com papel de parede ligado, superfície dentro do app acompanha o véu de
     transparência em vez de virar retângulo chapado (regra de vidro do CLAUDE.md). */
  /* Aviso "processo desatualizado": mesmo lugar do tui-pill, sem pulsar — é sugestão, não urgência.
     Menu flutuante sobre a conversa leva fundo sólido (regra do repo), não vidro. */
  .recarga-linha {
    display: flex; align-items: center; gap: var(--space-2); margin: 0 var(--space-4) var(--space-2);
    padding: 4px 4px 4px var(--space-3); border: 1px solid var(--border-subtle); border-radius: var(--radius-md);
    background: var(--surface-raised); font-size: var(--text-xs); color: var(--text-secondary);
  }
  .recarga-linha-text { flex: 1; min-width: 0; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .recarga-linha-btn {
    min-height: 44px; padding: 0 var(--space-3); border: 0; border-radius: var(--radius-md);
    background: var(--accent-dim); color: var(--text-primary); font-size: var(--text-xs); font-weight: 600; cursor: pointer;
  }
  .recarga-linha-btn:disabled { opacity: 0.5; cursor: default; }
  .recarga-linha-x { width: 44px; height: 44px; border: 0; background: transparent; color: var(--text-muted); font-size: 18px; cursor: pointer; }
  .recarga-pill {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    z-index: 21;
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: max-content;
    max-width: calc(100% - var(--space-6));
    padding: var(--space-2) var(--space-3) var(--space-2) var(--space-4);
    border: 1px solid var(--border-subtle, var(--border));
    border-radius: var(--radius-full, 999px);
    background: var(--bg-elevated, var(--bg-base));
    color: var(--text-secondary);
    font-size: var(--text-sm);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
  }
  .recarga-pill-text {
    flex: 1;
    min-width: 0;
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  .recarga-pill-btn {
    flex-shrink: 0;
    padding: var(--space-1) var(--space-3);
    border: 1px solid var(--accent);
    border-radius: var(--radius-full, 999px);
    background: transparent;
    color: var(--accent);
    font-size: var(--text-sm);
    font-weight: 600;
    cursor: pointer;
  }
  .recarga-pill-btn:disabled { opacity: 0.5; cursor: default; }
  .recarga-pill-x {
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: var(--radius-full, 999px);
    background: transparent;
    color: var(--text-tertiary, var(--text-secondary));
    font-size: var(--text-lg);
    line-height: 1;
    cursor: pointer;
  }
  .recarga-pill-x:hover { color: var(--text-primary); }

  .aviso-err {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    z-index: 22;
    max-width: calc(100% - var(--space-6));
    padding: var(--space-2) var(--space-4);
    border: 1px solid var(--warning);
    border-radius: var(--radius-full, 999px);
    background: var(--surface-raised);
    color: var(--text-primary);
    font-size: var(--text-sm);
    text-align: left;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.35);
    -webkit-tap-highlight-color: transparent;
  }
  .aviso-err:active { background: var(--bg-hover); }

  /* Dead state footer */
  .dead-title { font-weight: 600; color: var(--text-primary); }
  .dead-erro { color: var(--error); }
  .dead-acoes { display: flex; flex-direction: column; gap: var(--space-2); width: 100%; }
  .dead-btn {
    min-height: 44px; border-radius: var(--radius-md); border: 1px solid var(--border-subtle);
    background: transparent; color: var(--text-primary); font-size: var(--text-sm); font-weight: 600;
  }
  .dead-btn--primario { background: var(--accent); color: #fff; border-color: transparent; }
  .dead-btn:disabled { opacity: 0.6; }
  .dead-footer {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-5) var(--space-6);
    background: var(--bg-base);
  }

  .orq-footer-btns { display: flex; flex-wrap: wrap; justify-content: center; gap: var(--space-2); }

  .dead-text {
    font-size: var(--text-sm);
    color: var(--text-muted);
    text-align: center;
  }

  .sse-recusado {
    display: flex;
    justify-content: center;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-4);
    font-size: var(--text-sm);
    color: var(--text-muted);
  }
  .faixa-problema {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0 var(--space-3) var(--space-1);
    padding: 2px var(--space-2) 2px var(--space-3);
    font-size: var(--text-xs);
    color: var(--text-muted);
    background: var(--surface-inset);
    border-radius: var(--radius-md);
  }
  .faixa-problema-texto { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .faixa-problema.alerta {
    align-items: flex-start;
    padding: var(--space-2) var(--space-2) var(--space-2) var(--space-3);
    font-size: var(--text-sm);
    color: var(--text-primary);
    border-left: 3px solid var(--warning);
  }
  .faixa-problema.alerta .faixa-problema-texto { white-space: normal; overflow-wrap: anywhere; }
  .faixa-problema-dica { display: block; margin-top: var(--space-1); color: var(--text-muted); font-size: var(--text-xs); }
  .mods-ocultar { display: flex; justify-content: flex-end; margin: 0 var(--space-3); }
  .faixa-problema-fechar {
    background: transparent;
    border: 0;
    color: var(--text-muted);
    font-size: var(--text-base);
    line-height: 1;
    padding: 0 var(--space-1);
    cursor: pointer;
  }
  .sse-retry {
    background: var(--surface-raised);
    color: var(--text);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    padding: 2px var(--space-3);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .back-btn {
    height: 44px;
    padding: 0 var(--space-6);
    border: 1px solid var(--border-default);
    border-radius: var(--radius-md);
    color: var(--text-secondary);
    font-size: var(--text-sm);
    transition: background 180ms ease-out;
  }

  .back-btn:active {
    background: var(--bg-hover);
  }
</style>
