<script lang="ts">
  import { onMount } from 'svelte';
import * as m from '../paraglide/messages';
  import HangarMark from './icons/HangarMark.svelte';
  import Sidebar from './Sidebar.svelte';
  import SessionTabs from './SessionTabs.svelte';
  import { abrirConfig } from '../lib/configNav';
  import WorkspaceCommandPalette from './WorkspaceCommandPalette.svelte';
  import WorkspaceAttentionStrip from './WorkspaceAttentionStrip.svelte';
  import TerminalPanel from './TerminalPanel.svelte';
  import QuotaStrip from './QuotaStrip.svelte';
  import { quotaBarra } from '../lib/quotaBarra.svelte';
  import GitColuna from './git/GitColuna.svelte';
  import { ctxPanel, alternarColunaGit, larguraCtxAplicada } from '../lib/ctxPanel.svelte';
  import { shellLayout } from '../lib/shellLayout.svelte';
  import { sidebarPrefs } from '../lib/sidebarPrefs.svelte';
  import { arrasto } from '../lib/arrastoBloco.svelte';
  import Chat from '../screens/Chat.svelte';
  import Board from '../screens/Board.svelte';
  import Canvas from '../screens/Canvas.svelte';
  import Orq from '../screens/Orq.svelte';
  import { sessionsStore } from '../lib/sessionsStore.svelte';
  import { getConfig, getAtualizacao, waitsForUser } from '@hangar/core';
  import { atualizarUI } from '../lib/atualizarUI.svelte';
  import AtualizarSheet from './AtualizarSheet.svelte';
  import { getActiveId, selectServer } from '../lib/auth';
  import { hangarOf, liveTerminals, takeHangarTab, takeOwnerPanel } from '../lib/hangarTerminals.svelte';
  import { navMode } from '../lib/navMode.svelte';
  import { sidebarPin } from '../lib/sidebarPin.svelte';
  import type { AggSession } from '@hangar/core';
  import {
    aggregateWorkspaceActions,
    resolveWorkspaceChatTarget,
    workspaceSessionKey,
    type WorkspaceAction,
    type WorkspaceSessionRef,
    type WorkspaceView,
  } from '../lib/workspaceCommands';

  // Shell de DESKTOP (>=820px): sidebar fixa + chat largo. Reusa o componente Chat do mobile
  // sem alteracao; abaixo de 820px o App nem monta isto (fica o fluxo mobile intacto).
  interface Props {
    currentSession: string | null;
    // Key de remontagem servidor-aware ("<serverId>::<nome>"): homônimas em servidores diferentes
    // têm o MESMO nome — sem o servidor na key, trocar entre elas não remontava o Chat (SSE preso
    // no servidor antigo com o composer já falando com o novo).
    currentKey?: string | null;
    view: WorkspaceView;   // quadro/canvas = visualizações irmãs da lista+chat, mesma sidebar
    // Overlay do quadro/canvas: vem da ROTA (#/board|#/canvas/<serverId>/<nome>), não é estado daqui.
    // O shell não aponta nem restaura servidor — quem faz isso é o $effect da rota no App, num lugar só.
    overlaySession: { name: string; serverId: string } | null;
    onOpenBoardSession: (name: string, serverId: string) => void;
    onOpenCanvasSession: (name: string, serverId: string) => void;
    onCloseOverlay: () => void;
    onToggleBoard: () => void;
    onToggleCanvas: () => void;
    onToggleOrq: () => void;
    onNavigateToChat: (name: string) => void;
    onCompare: (ids: { serverId: string; name: string }[]) => void;
  }
  let {
    currentSession, currentKey = null, view, overlaySession,
    onOpenBoardSession, onOpenCanvasSession, onCloseOverlay, onToggleBoard, onToggleCanvas,
    onToggleOrq, onNavigateToChat, onCompare,
  }: Props = $props();

  let commandOpen = $state(false);
  let lastSession = $state<WorkspaceSessionRef | null>(null);
  let sidebarActions = $state<WorkspaceAction[]>([]);
  let chatActions = $state<WorkspaceAction[]>([]);

  // Painel de terminal real (xterm.js), faixa no rodape do shell. Um so por vez: o shell nao tem
  // "pane focado" hoje, entao quem diz QUAL sessao e o proprio Chat que chamou (um dos tres mounts).
  let terminalOpen = $state(false);
  let terminalSession = $state('');
  // Chave SERVER-AWARE (igual currentKey/workspaceSessionKey): dois servidores podem ter uma sessao
  // homonima. So o nome nao bastava — trocar de servidor com o mesmo nome na tela nao reexecutava o
  // efeito do TerminalPanel, e o socket ficava falando pro servidor VELHO (termUrl usa o servidor
  // ATIVO no momento da conexao, e so a troca do servidor nao muda `sessionName`).
  let terminalKey = $state('');
  // Sessao sem pane (sem terminal): o painel so mostra as abas dos atalhos, que sao tmux proprio.
  let terminalHeadless = $state(false);
  // Painel sem sessão nenhuma (aberto pelo chip com o Quadro/Canvas na tela): só as abas de atalho,
  // e a regra que fecha o painel quando a sessão sai da tela não vale pra ele.
  let shortcutsOnlyPanel = $state(false);
  function abrirTerminal(nome: string, serverId: string, headless = false, shortcutsOnly = false) {
    terminalSession = nome;
    terminalKey = workspaceSessionKey({ serverId, name: nome });
    terminalHeadless = headless;
    shortcutsOnlyPanel = shortcutsOnly;
    terminalOpen = true;
  }
  // Maximizado o painel cobre o chat mas continua translucido (mesmo veu do encaixado, ver
  // TerminalPanel.svelte) -- entao o chat/board/canvas por baixo (.desktop-main) precisa ficar
  // ESCONDIDO, senao o texto dele vaza por baixo do vidro. TerminalPanel avisa por callback porque
  // quem decide maximizar/desmaximizar (inclusive ao fechar o painel maximizado) e ele, nao aqui.
  let terminalMaximizado = $state(false);
  // Pin do trilho da Sidebar (recolhida = so icones): avisado por ela via onCollapsedChange, mesmo
  // padrao do onMaximizar acima. So esconde a sidebar com o terminal maximizado quando ela esta NESTE
  // estado -- fixada aberta continua visivel, dividindo a largura com o painel.
  let barraRecolhida = $state(false);

  // Capacidade do painel (Task 6, Step 8): `pty` e POSIX-only, entao um servidor Windows na mistura
  // nao tem o painel -- sem o gate o botao abriria um painel morto. Le do SERVIDOR ATIVO (GET
  // /api/config). Default true (assume capaz) pra nao piscar pro espelho enquanto a resposta ainda
  // nao chegou.
  let terminalCapaz = $state(true);
  // `getActiveId()` NAO e reativo (le localStorage, mesma ressalva de `sessoesNaTela` acima) -- so
  // ha como o efeito SABER que precisa recalcular via `currentKey`/`overlaySession` (route-driven).
  // Mas a decisao de REFAZER O FETCH e pela identidade do SERVIDOR, nao da rota: sem este cache, o
  // toggle quadro<->canvas (que muda `overlaySession` sem trocar servidor) dispararia GET /api/config
  // de novo a toa a cada clique.
  let ultimoServidorConsultado: string | null = null;
  $effect(() => {
    void currentKey; void overlaySession;
    const sid = getActiveId();
    if (sid === ultimoServidorConsultado) return;
    // A chave so grava dentro do then/catch, NUNCA antes do fetch sair (achado da revisao, Q1): o
    // efeito reexecuta a cada mudanca de ROTA (`overlaySession` e literal de objeto novo por render
    // em App.svelte, identidade nova mesmo com o mesmo servidor). Gravar `ultimoServidorConsultado`
    // aqui, antes do await, fazia uma reexecucao com o MESMO `sid` (ex: navegar pra outra sessao no
    // mesmo servidor enquanto o fetch anterior ainda voava) cair no guard acima e sair sem pedir de
    // novo -- a resposta em voo era descartada (o `vivo=false` do cleanup antigo silenciava o
    // `.then`) e `terminalCapaz` ficava travado no default OU no valor herdado do servidor anterior,
    // pra sempre. Sem `vivo`/cleanup: compara o servidor ATIVO de novo quando a resposta chega, nao
    // um booleano de "este efeito ainda e o mais recente".
    getConfig()
      .then((c) => {
        if (getActiveId() !== sid) return;   // trocou nesse meio-tempo -- resposta velha, descarta
        ultimoServidorConsultado = sid;
        terminalCapaz = c.somente_leitura.terminal_panel !== false;
      })
      // Falha de rede na config nao pode travar o botao: mantem o comportamento anterior (assume
      // capaz) e deixa o proprio clique do usuario revelar o erro real, se houver.
      .catch(() => {
        if (getActiveId() !== sid) return;
        ultimoServidorConsultado = sid;
        terminalCapaz = true;
      });
  });
  const rows = $derived<AggSession[]>(sessionsStore.rows);
  const hasAttention = $derived(rows.some(waitsForUser));

  // O shell é o dono do chrome global (navegação/paleta/atenção), então também segura uma referência
  // ao store agregado. O singleton continua abrindo só 1 EventSource por servidor mesmo com
  // Sidebar/Board montados: retain/release é refcount, não cria streams por consumidor.
  onMount(() => {
    sessionsStore.retain();
    return () => {
      sessionsStore.release();
      // Fecha a caixa ao desmontar o shell. O estado dela mora num store de MÓDULO (pra o botão da
      // tela Sobre alcançá-la), e store de módulo não morre junto com o componente: o App desmonta
      // este shell ao ir pra Custos/Arquivo, e o `BottomSheet` não chama `onClose` no destroy —
      // então voltar pro chat reabria a caixa sozinha, sem ninguém ter pedido. Antes, com estado
      // local, isso se resolvia por tabela.
      atualizarUI.fechar();
    };
  });

  // ── Botão Atualizar (só desktop: quem atualiza está na máquina onde o repo vive) ──────────────
  // Estado da caixa num store, e não numa variável daqui: quem PEDE a abertura nem sempre é
  // vizinho de quem DESENHA. O botão da tela Sobre vive dentro do modal de Configurações, montado
  // lá no App — passar callback de lá até aqui atravessaria três componentes que não têm nada a
  // ver com atualização.
  let temAtualizacao = $state(false);
  let versaoBackend = $state<string | null>(null);
  let commitsAtras = $state(0);

  /** Um estado de atualização "vivo" — mesmo teto que destrava o fechamento da caixa. */
  const TETO_ESTADO_MS = 10 * 60 * 1000;
  const recente = (ts?: string) =>
    !!ts && Date.now() - new Date(ts).getTime() < TETO_ESTADO_MS;
  // Qual falha já foi mostrada (o `ts` do estado). Guardado por viewer, no navegador: é conveniência
  // de quem está olhando, não estado do servidor — outra máquina precisa ver a mesma falha.
  const FALHA_VISTA = 'cp_atualizacao_falha_vista';
  let falhaVista = $state(
    (() => { try { return localStorage.getItem(FALHA_VISTA) ?? ''; } catch { return ''; } })(),
  );
  let falhaPendente = $state('');

  function fecharAtualizar() {
    atualizarUI.fechar();
    if (falhaPendente) {
      falhaVista = falhaPendente;
      falhaPendente = '';
      try { localStorage.setItem(FALHA_VISTA, falhaVista); } catch { /* aba privada: reabre uma vez */ }
    }
  }

  // Conferido na montagem e a cada 30min. O `fetch` de origin/main quem faz é o backend, no laço
  // dele — aqui só se lê o resultado, e por isso este intervalo pode ser folgado.
  onMount(() => {
    let vivo = true;
    const conferir = async () => {
      try {
        const d = await getAtualizacao();
        if (!vivo) return;
        // Duas razões para o botão existir, não uma. A segunda: o código novo já está no disco mas
        // o servidor ainda roda o anterior — quem puxou pela linha de comando e não reiniciou. A
        // caixa sabe dizer isso, mas sem esta condição não havia como CHEGAR nela: o botão só
        // nascia com commit novo no GitHub, e nesse caso não há nenhum.
        temAtualizacao = d.atualizacao_disponivel
          || d.versoes.repo !== d.versoes.backend;
        versaoBackend = d.versao_legivel?.backend ?? null;
        commitsAtras = d.atras ?? 0;
        // Atualização já em curso (outra aba a começou, ou esta página recarregou no meio): a
        // caixa volta a abrir sozinha, senão o progresso corre sem ninguém vendo.
        // "rodando" só reabre a caixa se for RECENTE. Um estado congelado (o processo morreu sem
        // escrever o desfecho, a máquina desligou no meio) reabriria o modal em toda carga de
        // página, para sempre — e, com a trava de fechamento, sem Escape nem × pra sair dele.
        if (d.estado?.fase === 'rodando' && recente(d.estado.ts)) atualizarUI.abrir();
        // FALHA também abre, e é o caso mais importante: a atualização derruba o backend e a
        // página recarrega, então o erro acontece com a caixa fechada. Sem isto ele nunca chega
        // em ninguém — a máquina fica na versão velha em silêncio, que é o pior desfecho possível.
        // Uma vez só por falha: o `ts` do estado é a marca, e fechar a caixa a registra.
        else if (d.estado?.fase === 'pronto' && d.estado.ok === false
                 && d.estado.ts && d.estado.ts !== falhaVista) {
          atualizarUI.abrir();
          falhaPendente = d.estado.ts;
        }
      } catch {
        // Servidor fora do ar ou rota ausente (servidor mais antigo): sem aviso, sem erro na tela.
      }
    };
    conferir();
    const t = setInterval(conferir, 1800_000);
    return () => { vivo = false; clearInterval(t); };
  });

  // Do store agregado que já está montado — nunca um fetch novo, e nunca um SSE a mais.
  const sessoesTrabalhando = $derived(rows.filter((row) => row.state === 'working').length);

  $effect(() => {
    void currentKey;
    if (!currentSession) return;
    const serverId = getActiveId();
    if (serverId) lastSession = { serverId, name: currentSession };
  });

  function selectView(next: WorkspaceView) {
    if (next === view) {
      // Num chat aberto por cima do quadro/canvas, clicar na aba ativa volta à visualização atrás.
      if (overlaySession) onCloseOverlay();
      return;
    }
    if (next === 'chat') {
      const target = resolveWorkspaceChatTarget(lastSession, overlaySession);
      if (!target) {
        onNavigateToChat('');
        return;
      }
      selectServer(target.serverId);
      onNavigateToChat(target.name);
    } else if (next === 'board') {
      onToggleBoard();
    } else if (next === 'orq') {
      // Caso EXPLÍCITO, não `else`: o `else` final cai no canvas, e uma visualização nova
      // acrescentada sem entrada aqui abriria o canvas em silêncio, sem erro de tipo.
      onToggleOrq();
    } else {
      onToggleCanvas();
    }
  }

  const navigationActions: WorkspaceAction[] = [
    {
      id: 'view:chat',
      title: m.shell_conversa(),
      detail: m.shell_espaco_chat(),
      keywords: ['chat', m.shell_conversa()],
      group: m.nav_navegacao(),
      run: () => selectView('chat'),
    },
    {
      id: 'view:board',
      title: m.shell_quadro(),
      detail: m.shell_sessoes_estado(),
      keywords: ['board', m.shell_quadro(), 'kanban'],
      group: m.nav_navegacao(),
      run: () => selectView('board'),
    },
    {
      id: 'view:canvas',
      title: m.shell_canvas(),
      detail: m.shell_org_livre(),
      keywords: ['canvas', m.shell_org_curto()],
      group: m.nav_navegacao(),
      run: () => selectView('canvas'),
    },
    {
      id: 'view:orq',
      title: m.shell_orq(),
      detail: m.shell_orq_detalhe(),
      keywords: ['orq', 'orquestracao', m.shell_orq()],
      group: m.nav_navegacao(),
      run: () => selectView('orq'),
    },
  ];
  const workspaceActions = $derived(
    aggregateWorkspaceActions([...navigationActions, ...sidebarActions, ...chatActions]),
  );

  function handleSidebarActionsChange(actions: WorkspaceAction[]) {
    sidebarActions = actions;
  }

  function handleChatActionsChange(actions: WorkspaceAction[]) {
    chatActions = actions;
  }

  function openSession(session: AggSession) {
    selectServer(session.serverId);
    onNavigateToChat(session.name);
  }

  function onShellKey(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if ((e.ctrlKey || e.metaKey) && (e.key === 'k' || e.key === 'K')) {
      e.preventDefault();
      commandOpen = true;
      return;
    }
    // Ctrl+B recolhe/expande a sidebar (mesmo atalho do VS Code). NUNCA com o foco no terminal
    // embutido: Ctrl+B é o prefixo do tmux, e roubá-lo ali mataria todo atalho do tmux do usuário.
    // Com o quadro/canvas segurando o recolhido, o toggle é clique morto (mesma regra do botão).
    if ((e.ctrlKey || e.metaKey) && (e.key === 'b' || e.key === 'B') && !e.shiftKey && !e.altKey) {
      if ((e.target as HTMLElement | null)?.closest?.('.tp, .xterm')) return;
      if (sidebarPin.forcedOverride === true) return;
      e.preventDefault();
      sidebarPin.toggleUser();
    }
  }

  // Split view (pareamento): N Chats lado a lado — assiste o GRUPO inteiro sem alternar.
  // Aberto pelo PairSheet (por membro ou "todas"); cada painel fecha no próprio ×; trocar a
  // sessão principal fecha tudo (o split é relativo a ela).
  let splitSessions = $state<string[]>([]);
  function openSplit(name: string) {
    if (name !== currentSession && !splitSessions.includes(name)) {
      splitSessions = [...splitSessions, name];
    }
  }
  $effect(() => {
    void (currentKey ?? currentSession);
    splitSessions = []; // trocou a principal (mesmo nome/outro servidor conta) -> fecha o split
  });

  // Follow-up visual: painel de contexto MONTADO = sessão aberta sem split (o Chat só renderiza o
  // DesktopSessionContext com showContextPanel) OU overlay (que passa showContextPanel=true).
  // Sem isso o toggle da barra estaria habilitado sem nada pra alternar — desabilitado (decisão).
  const ctxDisponivel = $derived(
    (!!currentSession && currentSession !== 'null' && currentSession !== 'undefined' && splitSessions.length === 0)
    || !!overlaySession,
  );
  // A barra do topo é PERMANENTE (decisão do usuário, 10/08/2026, referência OpenCode): ela é o
  // chrome do app — nova sessão, mais opções, configurações e o toggle do painel de contexto moram
  // ali, sempre no mesmo lugar. O que a configuração Trilho/Abas decide não é a existência da
  // barra, e sim ONDE ficam as SESSÕES: no trilho da esquerda ou como abas dentro dela (o próprio
  // SessionTabs esconde a tira quando o modo é trilho).
  // Antes ela nascia só no modo 'tabs' e com a sidebar recolhida — os mesmos comandos apareciam
  // ora aqui, ora no rodapé do trilho, dependendo de dois estados.
  // Terminal maximizado continua sendo exceção: ali o painel cobre a tela inteira de propósito.
  const barraDeAbas = $derived(!terminalMaximizado);
  // Modo abas = as sessões moram na barra do topo, e a barra lateral some. Sem isto a MESMA lista
  // aparecia nos dois lugares ao mesmo tempo (relatado 10/08/2026): antes a tira de abas exigia
  // sidebar recolhida, e ao tornar a barra permanente essa segunda condição se perdeu.
  // Por ora ela some por completo no modo abas — decisão do usuário, com a ressalva dele de que a
  // barra deve ganhar outras coisas no futuro.
  const sessoesNasAbas = $derived(navMode.mode === 'tabs' && !terminalMaximizado);
  // Toggle do painel de contexto FORA do painel: barra de abas (modo tabs) OU rodapé do rail
  // (modo rail com a sidebar recolhida e visível). Com toggle externo o painel não duplica o
  // botão nem vira aba vertical quando recolhido (follow-up visual).
  const toggleExterno = $derived(barraDeAbas || (barraRecolhida && !terminalMaximizado && navMode.mode === 'rail'));

  // Chaves SERVER-AWARE das sessoes com um Chat montado agora (os mesmos tres mounts abaixo). Fecha
  // o terminal sozinho quando a chave dele sai da tela (navegou pro board/canvas, trocou a
  // principal, fechou o split, OU trocou de SERVIDOR com o mesmo nome na tela). Por CHAVE, nao por
  // nome: comparar so o nome deixava passar batido servidor A "api" -> servidor B "api" -- o Chat
  // remonta (currentKey muda), mas o nome exibido e o mesmo, entao `sessoesNaTela.includes(nome)`
  // continuava true e o painel ficava aberto, com o socket preso no servidor VELHO.
  // `void currentKey` e proposital: currentSession sozinho NAO muda de valor nessa troca (mesma
  // string "api" nos dois servidores), entao so ler currentKey aqui garante o recalculo na hora certa
  // -- getActiveId() em si nao e reativo.
  // Servidor da sessao PRINCIPAL, UM lugar so: o da ROTA quando ela carrega um, senao o ATIVO. `||`
  // e nao `??`, igual ao SessionTabs.svelte:42 -- a forma legada #/chat/<nome> (aceita de proposito,
  // route.ts:30) chega aqui como currentKey "::<nome>", cujo serverId e a string VAZIA, e `??` so
  // captura null/undefined. Com as duas contas divergindo, terminalKey virava "::<nome>" enquanto
  // sessoesNaTela trazia "<ativo>::<nome>", e o $effect abaixo fechava o painel no mesmo flush.
  const serverIdPrincipal = $derived((currentKey?.split('::')[0] || getActiveId()) ?? '');

  // Linha da sessão em foco — pelo SERVIDOR e pelo nome. Só pelo nome, homônimas em servidores
  // diferentes devolviam a primeira da lista: o git abria com o cwd do repo errado, ou nem abria
  // (a de outro servidor sem branch). Só cai no nome quando a rota é a forma legada, sem servidor.
  // Painel de contexto na tela: a MESMA condição que decide o `showContextPanel` dos dois Chats
  // abaixo. Duas contas separadas divergiriam e a coluna ficaria reservada sem nada dentro.
  const ctxNaTela = $derived(
    (view === 'chat' && !!currentSession && currentSession !== 'null' && currentSession !== 'undefined'
      && splitSessions.length === 0)
    || (!!overlaySession && (view === 'board' || view === 'canvas')),
  );
  let ctxHost = $state<HTMLElement | null>(null);

  // Formato de dock ("Aparência → Altura da barra lateral → Só o conteúdo"): a barra vira caixa
  // centrada de altura do conteúdo, e a coluna ENCOSTADA nela tem que virar junto — senão uma peça
  // é caixa e a vizinha é parede de ponta a ponta, coladas. A regra é da POSIÇÃO, não da coluna de
  // git: quem é o primeiro bloco muda com o arranjo. CSS não alcança um irmão, então a medida sai
  // de um ResizeObserver na barra — um só, aqui, em vez de um por coluna.
  const dockLigado = $derived(sidebarPrefs.height === 'content');

  // Trilhos do grid: a barra lateral na primeira coluna (largura dela) e, depois, uma coluna por
  // grupo do arranjo. A da conversa é a elástica, com o piso de 360px — a largura mais estreita em
  // que o app ainda se lê (abaixo de 820px ele já usa o arranjo de celular). As outras são `auto`:
  // cada bloco declara a própria largura, e a coluna de um bloco escondido encolhe a zero sozinha.
  const trilhos = $derived(
    ['auto', ...shellLayout.colunas.map((c) => (c.includes('chat') ? 'minmax(360px, 1fr)' : 'auto'))]
      .join(' '),
  );
  let alturaSidebar = $state(0);
  $effect(() => {
    if (!dockLigado) { alturaSidebar = 0; return; }
    const alvo = document.querySelector('.sidebar');
    if (!alvo) return;
    const medir = () => { alturaSidebar = alvo.getBoundingClientRect().height; };
    const ro = new ResizeObserver(medir);
    ro.observe(alvo);
    medir();
    return () => ro.disconnect();
  });
  // Recolhido COM toggle externo o painel some por inteiro (regra do próprio painel): a coluna
  // tem que sumir junto, senão fica uma faixa vazia do tamanho do trilho.
  const larguraCtxSlot = $derived(
    ctxPanel.recolhido && toggleExterno ? 0 : larguraCtxAplicada(),
  );

  const sessaoFoco = $derived(
    rows.find((r) => r.name === currentSession && (!serverIdPrincipal || r.serverId === serverIdPrincipal))
    ?? rows.find((r) => r.name === currentSession),
  );

  const sessoesNaTela = $derived.by(() => {
    if (view === 'board' || view === 'canvas') {
      return overlaySession ? [workspaceSessionKey(overlaySession)] : [];
    }
    // Orq não monta Chat nenhum: sessão na tela é lista vazia, e o terminal fecha ao navegar pra cá.
    if (view === 'orq') return [];
    void currentKey;
    if (!currentSession || currentSession === 'null' || currentSession === 'undefined') return [];
    // O SPLIT (par) segue o ativo de proposito: o Chat do split ja e ativo-based (nao recebe
    // connKey) — alinhar so o terminal a outro servidor quebraria a coerecia do split inteiro.
    const serverIdAtivo = getActiveId() ?? '';
    return [currentSession, ...splitSessions].map((nome) =>
      workspaceSessionKey({ serverId: nome === currentSession ? serverIdPrincipal : serverIdAtivo, name: nome }));
  });
  $effect(() => {
    if (terminalOpen && !shortcutsOnlyPanel && !sessoesNaTela.includes(terminalKey)) terminalOpen = false;
  });

  // Sessão que o usuário está vendo (Chat, ou o overlay do Quadro/Canvas). Orq não monta Chat.
  const onScreenSession = $derived(
    overlaySession ? { name: overlaySession.name, serverId: overlaySession.serverId }
      : currentSession && view !== 'board' && view !== 'canvas' && view !== 'orq'
        ? { name: currentSession, serverId: serverIdPrincipal } : null,
  );

  // Pedido de aba No Hangar (chip, cartão da pergunta, tile) sem painel aberto NAQUELE servidor: abre o
  // painel da sessão na tela; sem sessão na tela (Quadro, Canvas), abre o painel só com as abas de
  // atalho. Painel aberto de outro servidor conta como fechado. Pedido de terminal que já não
  // existe é descartado, senão reabriria o painel a cada fechamento. O pedido fica pro TerminalPanel
  // consumir quando montar (ele seleciona a aba do terminal).
  $effect(() => {
    const serverId = Object.keys(liveTerminals.panelRequest)[0];
    if (!serverId) return;
    if (terminalOpen && terminalKey.split('::')[0] === serverId) return;
    const id = liveTerminals.panelRequest[serverId];
    if (!hangarOf(serverId).some((t) => t.id === id)) { takeHangarTab(serverId); return; }
    const onScreen = onScreenSession;
    if (onScreen && onScreen.serverId === serverId) {
      const headless = rows.find((r) => r.name === onScreen.name && r.serverId === serverId)?.headless === true;
      abrirTerminal(onScreen.name, serverId, headless);
    } else {
      abrirTerminal('', serverId, true, true);
    }
  });

  // Pedido do painel da sessão dona de um terminal "Na sessão" (cartão da pergunta): leva a sessão pra
  // tela, se ainda não está, e abre o painel; a aba vem de shortcutTerminals.focus. Sessão que não
  // existe mais descarta o pedido.
  let ownerNavKey = '';
  $effect(() => {
    const req = liveTerminals.ownerPanelRequest;
    if (!req) { ownerNavKey = ''; return; }
    const row = rows.find((r) => r.serverId === req.serverId && r.name === req.owner);
    if (!row) { takeOwnerPanel(); return; }
    const onScreen = onScreenSession;
    if (onScreen && onScreen.serverId === req.serverId && onScreen.name === req.owner) {
      takeOwnerPanel();
      abrirTerminal(req.owner, req.serverId, row.headless === true);
      return;
    }
    const key = workspaceSessionKey({ serverId: req.serverId, name: req.owner });
    if (ownerNavKey === key) return;
    ownerNavKey = key;
    openSession(row);
  });

  // Overlay do quadro: o Chat REAL (mesmo componente do resto do app) por cima do kanban, em vez de
  // navegar pra fora. O quadro fica montado atrás — volta intacto, com o mesmo scroll. Uma instância
  // por vez: o overlay cobre a .desktop-main inteira, então não dá pra clicar noutro card sem fechar.
  // Quem abre/fecha é a ROTA (#/board/<serverId>/<nome> vs #/board): não há estado local, nem
  // captura/restauração de servidor ativo, nem teardown a acertar — sair da rota já desfaz tudo.

  // Esc fecha — mas só quando o overlay é o dono do Esc. Todo sheet/espelho/preview aberto por dentro
  // já se fecha no próprio keydown de window (BottomSheet.svelte:116, Chat.svelte:739) e nenhum deles
  // para a propagação; sem esta guarda um único Esc fecharia o sheet E o overlay atrás dele.
  // CAPTURA (3o arg = true) de propósito: na fase de bubble o Svelte já teria feito o flush SÍNCRONO
  // do handler do sheet, e o dialog sumiria do DOM antes de eu poder vê-lo (verificado ao vivo — a
  // versão bubble fechava os dois de uma vez). Na captura nada reagiu ainda: o DOM ainda mostra quem
  // estava aberto ANTES da tecla. Por isso a checagem é no DOM e não em e.defaultPrevented — que só
  // pegaria os overlays que o Chat rastreia, e não os sheets abertos pelo Composer.
  $effect(() => {
    if (!overlaySession) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (document.querySelector('[role="dialog"]:not(.board-overlay)')) return;
      // Visor de arquivo aberto por cima (Task 11, B6): o Esc dele pertence ao Chat
      // (onGlobalKey fecha so o visor). Sem esta guarda a CAPTURA fechava o overlay do
      // board/canvas antes de o visor fechar — o arquivo sumia junto com a rota num Esc só.
      // getClientRects: display:none (desktop estreito) nao conta como visor aberto.
      const visor = document.querySelector<HTMLElement>('[data-arq-visor]');
      if (visor && visor.getClientRects().length > 0) return;
      // CAPTURA na window roda ANTES do onkeydown (bolha) do TerminalPanel — sem esta guarda, Esc
      // digitado dentro do xterm (que deve chegar no agente, Task 5/I4) fechava o overlay do board
      // primeiro, ninguem via a tecla.
      if ((e.target as HTMLElement | null)?.closest('.tp')) return;
      onCloseOverlay();
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  });

  // (O medidor da largura da sidebar — --cp-nav-w + ResizeObserver — saiu aqui junto com o
  // centro-fixo da Task 17: o único consumidor era o --recuo-esq do Chat, que virou zero com o
  // item A. Medidor morto = observer rodando à toa a cada sessão.)
</script>

<svelte:window onkeydown={onShellKey} />

<div class="desktop-shell">
  {#if barraDeAbas}
    <!-- PRIMEIRA faixa da janela, fora da linha sidebar|conteúdo: ela atravessa a tela inteira,
         inclusive por cima do trilho. Enquanto morava dentro da coluna do conteúdo, começava onde a
         sidebar terminava. Terminal maximizado a esconde junto com o resto (`barraDeAbas` já cobre).
         Ações delegam à bridge da Sidebar, que segue montada mesmo escondida no modo abas. -->
    <SessionTabs {currentKey} onSelect={openSession}
                 onOpenConfig={() => abrirConfig('root', getActiveId())}
                 onIrParaContas={() => abrirConfig('contas', getActiveId())}
                 {temAtualizacao} versao={versaoBackend} atras={commitsAtras}
                 onAbrirAtualizar={() => atualizarUI.abrir()}
                 {ctxDisponivel} />
  {/if}

  <div class="shell-linha"
       style:grid-template-columns={trilhos}
       style:grid-template-rows={`repeat(${shellLayout.linhas}, 1fr)`}>
  <!-- ESCONDIDA, não desmontada, no modo abas: a barra do topo delega "nova sessão", "mais opções" e
       o menu de contexto da aba pra dentro da Sidebar (sidebarBridge). Um `{#if}` aqui tiraria ela do
       DOM e esses três botões virariam nada. -->
  <div class="sidebar-wrap" class:oculta={sessoesNasAbas}
       class:tp-max-hide={terminalMaximizado && barraRecolhida}>
    <Sidebar {currentSession} onSelect={onNavigateToChat} {onCompare}
             boardActive={view === 'board'}
             canvasActive={view === 'canvas'}
             orqActive={view === 'orq'}
             onWorkspaceActionsChange={handleSidebarActionsChange}
             {view} onSelectView={selectView} onOpenCommand={() => (commandOpen = true)}
             onCollapsedChange={(v) => (barraRecolhida = v)}
             {ctxDisponivel} {overlaySession} />
  </div>

  <!-- `branch != null`: sessão sem repositório não abre a coluna nem por estado salvo — lá o git
       só responde "not a git repository". -->
  {#if ctxPanel.colunaGit && currentSession && view === 'chat' && sessaoFoco?.branch != null}
    <!-- Coluna de git: entre a sidebar e a conversa, do repo da sessão em foco. A direita segue
         com Contexto/Arquivos — são escopos iguais, painéis diferentes. -->
    <GitColuna
      sessionName={currentSession}
      cwd={sessaoFoco?.cwd ?? null}
      coluna={shellLayout.coluna('git')}
      linha={shellLayout.linha('git')}
      empilhado={shellLayout.empilhado('git')}
      dock={dockLigado && shellLayout.ehVizinhoDaSidebar('git') && !shellLayout.empilhado('git')}
      alturaDock={alturaSidebar}
      onFechar={alternarColunaGit} />
  {/if}

  <div class="desktop-com-terminal" data-bloco="chat"
       style:grid-column={shellLayout.coluna('chat')} style:grid-row={shellLayout.linha('chat')}>
  <main class="desktop-main" class:split={splitSessions.length > 0} class:has-attention={hasAttention}
        class:tp-max-hide={terminalMaximizado}>
    {#if hasAttention}
      <div class="workspace-attention-layer">
        <WorkspaceAttentionStrip {rows} onOpenSession={openSession} />
      </div>
    {/if}

    {#if view === 'orq'}
      <!-- Sem overlay de card: quem abre sessão daqui vai pro chat normal. -->
      <div class="workspace-view">
        <Orq onNavigateToChat={onNavigateToChat} />
      </div>
    {:else if view === 'board' || view === 'canvas'}
      <div class="workspace-view">
        {#if view === 'board'}
          <Board onOpenSession={onOpenBoardSession} />
        {:else}
          <Canvas onOpenSession={onOpenCanvasSession} />
        {/if}
      </div>
      {#if overlaySession}
        <!-- Overlay do chat compartilhado entre board e canvas (mesma rota-overlay). {#key}: o Chat
             guarda estado pesado amarrado à sessão (SSE, histórico) e precisa remontar por sessão —
             mesma razão do {#key currentKey ?? currentSession} abaixo. Inclui o SERVIDOR pelo mesmo
             motivo do currentKey: homônimas em servidores diferentes têm o mesmo nome, e só o nome na
             key deixaria o Chat preso no servidor antigo. -->
        {#key `${workspaceSessionKey(overlaySession)}#${sessionsStore.epoca(overlaySession.serverId, overlaySession.name)}`}
          {@const overlayName = overlaySession.name}
          <div class="board-overlay" class:aba-faixa={barraRecolhida && !terminalMaximizado}
               role="region" aria-label={m.shell_chat_da_sessao()}>
            <button class="split-close" onclick={onCloseOverlay}
                    aria-label={m.shell_fechar_chat()} title={m.shell_fechar_esc()}>×</button>
            <Chat
              sessionName={overlayName}
              desktop={true}
              onBack={onCloseOverlay}
              onNavigateToChat={onNavigateToChat}
              onOpenTerminalPanel={(headless) => abrirTerminal(overlayName, overlaySession.serverId, headless)}
              terminalPanelOpen={terminalOpen && terminalKey === workspaceSessionKey(overlaySession)}
              terminalPanelDisponivel={terminalCapaz}
              topInset={hasAttention ? 52 : 0}
              onOpenWorkspacePalette={() => (commandOpen = true)}
              showContextPanel={true}
              {ctxHost}
              ctxToggleExterno={toggleExterno}
              publishWorkspaceActions={true}
              onWorkspaceActionsChange={handleChatActionsChange}
            />
          </div>
        {/key}
      {/if}
    {:else if currentSession && currentSession !== 'null' && currentSession !== 'undefined'}
      <!-- A época entra na chave: matar `x` e criar outra `x` dá o mesmo nome, e sem ela o Chat da
           morta seguia montado mostrando a conversa antiga enquanto a nova subia. -->
      {#key `${currentKey ?? currentSession}#${sessionsStore.epoca(serverIdPrincipal, currentSession)}`}
        {@const cur = currentSession}
        <div class="pane">
          <Chat
            sessionName={cur}
            desktop={true}
            onBack={() => onNavigateToChat('')}
            onNavigateToChat={onNavigateToChat}
            onOpenSplit={openSplit}
            onOpenTerminalPanel={(headless) => abrirTerminal(cur, serverIdPrincipal, headless)}
            terminalPanelOpen={terminalOpen && terminalKey === workspaceSessionKey({ serverId: serverIdPrincipal, name: cur })}
            terminalPanelDisponivel={terminalCapaz}
            topInset={hasAttention ? 52 : 0}
            onOpenWorkspacePalette={() => (commandOpen = true)}
            showContextPanel={splitSessions.length === 0}
            {ctxHost}
            splitTab={splitSessions.length > 0}
            ctxToggleExterno={toggleExterno}
            publishWorkspaceActions={true}
            onWorkspaceActionsChange={handleChatActionsChange}
          />
        </div>
      {/key}
      {#each splitSessions as split (split)}
        <div class="pane">
          <!-- O ✕ mora na aba fina do Chat (splitTab) — sem botão flutuante por cima do conteúdo. -->
          <Chat
            sessionName={split}
            desktop={true}
            splitTab={true}
            onCloseSplit={() => (splitSessions = splitSessions.filter((s) => s !== split))}
            onBack={() => (splitSessions = splitSessions.filter((s) => s !== split))}
            onNavigateToChat={onNavigateToChat}
            onOpenTerminalPanel={(headless) => abrirTerminal(split, getActiveId() ?? '', headless)}
            terminalPanelOpen={terminalOpen && terminalKey === workspaceSessionKey({ serverId: getActiveId() ?? '', name: split })}
            terminalPanelDisponivel={terminalCapaz}
            topInset={hasAttention ? 52 : 0}
            onOpenWorkspacePalette={() => (commandOpen = true)}
          />
        </div>
      {/each}
    {:else}
      <!-- Compensa a faixa de abas quando ela existe: o empty centraliza no .desktop-main, que
           começa ABAIXO dos 44px da barra — sem compensar, o centro visual ficaria 22px abaixo do
           centro do canvas (follow-up visual, como o OpenCode). translateY é determinístico e
           acompanha resize (recentralização pura). -->
      <div class="desktop-empty" class:compensa-faixa={barraDeAbas}>
        <div class="empty-mark"><HangarMark size={72} /></div>
        <p class="empty-title">{m.shell_selecione_sessao()}</p>
        <!-- A dica aponta pra ONDE as sessões estão, e isso agora é `sessoesNasAbas`, não a
             existência da barra: ela é permanente, então `barraDeAbas` mandaria todo mundo pras
             abas mesmo com a lista na barra lateral. -->
        <p class="empty-sub">{sessoesNasAbas ? m.shell_ou_crie_abas() : m.shell_ou_crie_barra()}</p>
      </div>
    {/if}
  </main>
  <TerminalPanel sessionName={terminalSession} connKey={terminalKey} open={terminalOpen} headless={terminalHeadless}
                 onClose={() => { terminalOpen = false; shortcutsOnlyPanel = false; }}
                 onMaximizar={(v) => (terminalMaximizado = v)} />
  </div>

  <!-- Coluna do painel de contexto. O painel continua sendo FILHO do Chat (ele depende de 43
       props calculadas lá dentro); o que muda é onde ele desenha — o Chat reparenta o nó pra cá.
       Sem isto o painel era um card absoluto por cima da conversa, e não tinha como ele trocar de
       lugar com a coluna de git. Quem sabe se há painel é o mesmo sinal que o Chat usa pra montá-lo. -->
  {#if ctxNaTela && !terminalMaximizado}
    <div class="ctx-slot" data-bloco="ctx" bind:this={ctxHost} style:--cp-ctx-w={larguraCtxSlot + 'px'}
         style:grid-column={shellLayout.coluna('ctx')} style:grid-row={shellLayout.linha('ctx')}
         class:empilhado={shellLayout.empilhado('ctx')}
         class:dock={dockLigado && shellLayout.ehVizinhoDaSidebar('ctx')
                     && !shellLayout.empilhado('ctx') && alturaSidebar > 0}
         style:--col-h={alturaSidebar ? Math.round(alturaSidebar) + 'px' : null}></div>
  {/if}
  </div><!-- /.shell-linha -->

  <!-- Faixa de cota (Task 9): irmã de .shell-linha dentro de .desktop-shell — base absoluta
       da janela, ABAIXO do painel de terminal. Existe com qualquer conta conhecida (a regra é
       do faixaDeCota: sem conta nenhuma, não há faixa). Leva à aba Contas por rota, nunca
       importando o componente da aba (contrato de posse do lote). serverKey = currentKey do App
       ("<serverId>::<nome>"): a troca de sessão/servidor no shell re-busca o estado; o endpoint
       é do servidor ATIVO. Desde a pílula do topo (QuotaPill) ela é o modo EXPANDIDO: nasce
       recolhida e quem abre é o "Mostrar na barra" do popover (lib/quotaBarra). -->
  {#if quotaBarra.aberta}
    <QuotaStrip
      serverKey={currentKey?.split('::')[0] || getActiveId() || ''}
      onIrParaContas={() => abrirConfig('contas', getActiveId())}
    />
  {/if}

  <!-- Marca de onde o bloco arrastado vai cair: um véu sobre o alvo e uma barra grossa na borda
       mirada. `position: fixed` com o rect medido, porque o alvo pode ser qualquer bloco e a marca
       não pode entrar na conta do layout de nenhum deles. -->
  {#if arrasto.alvo}
    {@const a = arrasto.alvo}
    <div class="solta-veu" aria-hidden="true"
         style:left={a.rect.left + 'px'} style:top={a.rect.top + 'px'}
         style:width={a.rect.width + 'px'} style:height={a.rect.height + 'px'}></div>
    <div class="solta-borda" aria-hidden="true" data-borda={a.borda}
         style:left={a.rect.left + 'px'} style:top={a.rect.top + 'px'}
         style:width={a.rect.width + 'px'} style:height={a.rect.height + 'px'}></div>
  {/if}

  <WorkspaceCommandPalette
    open={commandOpen}
    {rows}
    {view}
    actions={workspaceActions}
    onClose={() => (commandOpen = false)}
    onOpenSession={openSession}
  />

  <AtualizarSheet open={atualizarUI.aberta} onClose={fecharAtualizar}
                  trabalhando={sessoesTrabalhando} />
</div>

<style>

  /* COLUNA, não linha: a barra do topo é a primeira faixa e atravessa a janela inteira — inclusive
     por cima do trilho, como no OpenCode (decisão do usuário, 10/08/2026). Antes ela vivia dentro
     da coluna do conteúdo e por isso começava onde a sidebar terminava.
     A linha de antes (sidebar | conteúdo) virou a `.shell-linha` logo abaixo, com o mesmo
     comportamento — só deixou de ser o elemento raiz. */
  .desktop-shell {
    display: flex;
    flex-direction: column;
    height: 100vh;
    width: 100%;
    overflow: hidden;
  }
  /* GRID, não flex: os blocos precisam poder trocar de coluna E dividir uma coluna em duas linhas,
     e no grid isso é só `grid-column`/`grid-row` em cada um — o DOM nunca muda. Reagrupar os
     blocos dentro de divs de coluna (o caminho óbvio no flex) faria a conversa trocar de pai a
     cada rearranjo, e trocar de pai no Svelte destrói e recria o componente: SSE novo e histórico
     recarregado a cada arrasto. Os trilhos vêm por style inline, do arranjo. */
  .shell-linha {
    display: grid;
    flex: 1;
    /* SEM fundo próprio, de propósito. Cheguei a pintar `--surface-inset` aqui achando que a costura
       vertical entre o trilho e o chat era diferença de cor — não era: medido na tela do usuário,
       `.shell-linha`, `.message-list`, `.chat-screen` e `body` davam todos rgb(248,246,242). A
       causa é a SOMBRA do cartão flutuante do trilho sendo coberta pela coluna do chat (ver o
       z-index em Sidebar.svelte). Pintar aqui era tinta sobre tinta igual. */
    /* min-height/min-width: 0 pelo mesmo motivo documentado na .desktop-com-terminal — item flex
       nasce com min-* auto e se recusa a encolher abaixo do conteúdo, empurrando o painel de
       contexto pra fora da janela. */
    min-height: 0;
    min-width: 0;
  }
  /* Coluna AQUI, no wrapper — a .desktop-main segue exatamente como estava (regra abaixo intocada),
     entao .desktop-main.split continua "display: flex" e os dois chats do split seguem lado a lado.
     position:relative faz o terminal maximizado (.tp.max { position: absolute; inset: 0 }) cobrir
     so esta area, nao a Sidebar. */
  .desktop-com-terminal {
    display: flex;
    flex-direction: column;
    flex: 1;
    /* min-width: 0 junto do min-height: 0 — item flex nasce com min-width: auto e se RECUSA a
       encolher abaixo do proprio conteudo. Sem isto, uma linha longa dentro do chat (um bloco de
       codigo, uma saida de comando) estica esta coluna e empurra o painel de contexto pra FORA da
       janela; como ela tem overflow: hidden, nao vira nem rolagem — o painel e a borda da sidebar
       simplesmente somem. Medido 08/08/2026 numa janela de 1524px: esta div e a .desktop-main
       abaixo dela mediam 1557 comecando em 282, e o .session-context caia em 1575..1827, inteiro
       fora da tela. O conserto ja existia no filho (.desktop-main, logo abaixo) e no ramo do split
       (.desktop-main.split .pane) — faltou no pai, que e quem manda.
       A regra que isto garante: conteudo nunca empurra o layout, ele rola ou e cortado dentro da
       propria caixa.
       O piso de 360px da conversa nao mora mais aqui: ele virou o `minmax(360px, 1fr)` do trilho
       do grid (ver `trilhos`). No item, `min-width: 0` continua sendo o certo — e o que impede o
       conteudo de empurrar o layout. */
    min-width: 0;
    min-height: 0;
    position: relative;
  }
  .desktop-main {
    flex: 1;
    min-width: 0;
    height: 100%;
    position: relative;
    overflow: hidden;
  }
  /* Coluna do painel de contexto: só reserva a faixa: quem desenha é o painel reparentado aqui
     pelo Chat. `display: flex` pra ele esticar na altura sem precisar saber o tamanho da janela.
     Abaixo de 1280px o painel é `display: none` (regra dele) — a coluna some pela mesma régua,
     senão sobra uma faixa vazia do lado da conversa. */
  .ctx-slot {
    width: var(--cp-ctx-w, 264px);
    display: flex;
    min-height: 0;
    min-width: 0;
  }
  /* Dividindo a coluna com outro bloco, a folga de baixo sai: as duas caixas empilhadas ficam
     separadas pela margem de uma só, senão o vão entre elas é o dobro do que há nas laterais. */
  .ctx-slot.empilhado :global(.session-context) { margin-bottom: 0; }
  /* Mesmo alinhamento do `.git-coluna.empilhado`: o trilho vem do mais largo e os dois esticam
     até ele, pra os empilhados lerem como uma coluna só. */
  .ctx-slot.empilhado { min-width: 100%; }
  /* Dock: a coluna encosta na barra lateral e copia o formato dela (altura do conteúdo, centrada).
     Mesma regra que a `.git-coluna.flutuante` aplica quando quem está ali é o git. */
  .ctx-slot.dock {
    align-self: center;
    height: var(--col-h, auto);
    max-height: calc(100% - var(--space-8));
  }
  /* "Colados" desfaz o dock, igual à coluna de git: a barra vira parede e a vizinha também. */
  :global(html[data-panels='edge']) .ctx-slot.dock {
    align-self: stretch;
    height: auto;
    max-height: none;
  }
  @media (max-width: 1279px) {
    .ctx-slot { display: none; }
  }
  /* Terminal maximizado: esconde o chat/board/canvas por baixo (o painel de contexto da direita
     vem de graca, e um descendente de .desktop-main via Chat.svelte). `visibility`, NAO
     `display: none` -- nao e o fit() do xterm (o TerminalPanel mora FORA de .desktop-main, irmao
     dela dentro de .desktop-com-terminal; maximizado ele ancora em position:absolute/inset:0 nesse
     irmao, sem depender desta caixa). Quem depende e o CHAT: display:none tiraria a lista de
     mensagens da arvore de layout e o scroll dela se perderia -- ao desmaximizar, o chat
     reapareceria voltado pro topo. */
  .desktop-main.tp-max-hide { visibility: hidden; }
  /* Wrapper da Sidebar: so existe pra dar um lugar pra esconder ela quando o terminal maximiza.
     display:contents por padrao -- nao vira caixa propria, a <aside> do Sidebar continua filha
     direta do flex de .desktop-shell (largura 270px/56px dela, intocada). Terminal maximizado:
     display:none aqui, DIFERENTE do visibility:hidden do .desktop-main acima -- ali quem depende da
     caixa existir e o scroll do chat, nao o xterm (ver comentario acima). Aqui a caixa da Sidebar
     TAMBEM tem algo dependendo dela: o scroll da lista de sessoes some no Chromium quando o wrapper
     vira display:none (zera o scrollTop) -- aceito de proposito, porque o espaco vazio da coluna
     incomodaria mais do que achar a lista de volta no topo. So entra `tp-max-hide` com a sidebar
     TAMBEM no trilho (`barraRecolhida`) -- fixada aberta continua visivel, dividindo a largura com
     o painel. */
  .sidebar-wrap { display: contents; }
  /* A barra lateral fica FORA do arranjo: primeira coluna, altura inteira, sempre. Ela é o chrome
     do app, não um painel da sessão (mesma divisão do MonoCode). Alcança a filha porque o wrapper
     é `display: contents` e não gera caixa — quem é item do grid é a `.sidebar`. */
  .sidebar-wrap :global(.sidebar) { grid-column: 1; grid-row: 1 / -1; }
  /* `display: none` no WRAP não bastaria: ele é `display: contents`, então quem ocupa espaço é a
     `.sidebar` filha — esconder o pai que não gera caixa não esconde a filha. Alcança a filha. */
  .sidebar-wrap.oculta :global(.sidebar) { display: none; }
  .sidebar-wrap.tp-max-hide { display: none; }
  .workspace-attention-layer {
    position: absolute;
    /* Subiu junto com a saida do seletor de view (que ocupava a faixa de 4-48px). */
    top: 8px;
    left: 0;
    right: 0;
    z-index: 39;
    display: flex;
    justify-content: center;
    pointer-events: none;
  }
  .workspace-view {
    height: 100%;
    box-sizing: border-box;
    /* Sem o seletor flutuante, so sobra a folga do topo; com a fila "Precisa de voce" no ar,
       o quadro/canvas ainda desce pra nao ficar por baixo dela. */
    padding-top: 8px;
  }
  .desktop-main.has-attention .workspace-view { padding-top: 60px; }
  /* Split: chats lado a lado como CARDS de uma janela só (referência 2026-08-21: cabeçalho vira
     a aba fina do Chat, splitTab). Fundo no --glass-panel pra acompanhar o slider Transparência. */
  .desktop-main.split { display: flex; gap: 10px; padding: 8px 10px; }
  .pane { height: 100%; position: relative; overflow: hidden; }
  .desktop-main.split .pane {
    flex: 1;
    min-width: 0;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--glass-panel);
  }
  /* Overlay: cobre só a .desktop-main (a sidebar segue viva ao lado), com o quadro montado atrás
     preservando o scroll. Sem border-left — a sidebar já tem border-right, dobraria a linha.
     Fade SEM transform de propósito: os sheets do Chat são position:fixed (BottomSheet.svelte:159) e
     um transform aqui viraria containing block deles, clipando-os na pane (mesma regra do
     Chat.svelte:912). Só a opacidade anima. */
  .board-overlay {
    position: absolute; inset: 0; z-index: 30;
    background: var(--bg-base);
    animation: overlay-in 160ms var(--ease-out);
  }
  @keyframes overlay-in { from { opacity: 0; } to { opacity: 1; } }
  .split-close {
    /* right soma --cp-wco-right (app.css): no PWA em window-controls-overlay este × cairia
       exatamente embaixo do × da janela. Zero fora desse modo. */
    position: absolute; top: 8px; right: calc(10px + var(--cp-wco-right)); z-index: 20;
    width: 28px; height: 28px;
    display: flex; align-items: center; justify-content: center;
    border: 1px solid var(--border-subtle); border-radius: var(--radius-sm);
    background: var(--bg-elevated); color: var(--text-secondary);
    font-size: 16px; line-height: 1; cursor: pointer;
  }
  .split-close:hover { color: var(--text-primary); background: var(--bg-hover); }
  /* Com a faixa de abas no topo (sidebar recolhida), o × do overlay caía 8px abaixo da faixa e
     parecia parte dela (achado do gate final, see 04). Folga de 16px separa o botão da faixa. */
  .board-overlay.aba-faixa .split-close { top: calc(16px + 44px); }
  .desktop-empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
  }
  /* --cp-tabs-h espelha a altura da .tabs-bar (SessionTabs): a compensação é metade dela. A var
     mora aqui porque o empty não é filho da barra — definir no .desktop-com-terminal alcança os
     dois lados do contrato sem número mágico duplicado no shell. */
  .desktop-com-terminal { --cp-tabs-h: 44px; }
  .desktop-empty.compensa-faixa { transform: translateY(calc(var(--cp-tabs-h) / -2)); }
  /* marca discreta no maior vazio do app — presença de marca sem competir com o texto */
  .empty-mark { color: var(--accent); opacity: 0.22; margin-bottom: var(--space-4); }
  .empty-title { font-size: var(--text-lg); color: var(--text-secondary); font-weight: 500; }
  .empty-sub { font-size: var(--text-sm); color: var(--text-muted); }

  /* Marca do arrasto. `pointer-events: none` é obrigatório: ela fica sob o cursor o tempo todo, e
     capturando o ponteiro o `elementFromPoint` passaria a achar a própria marca em vez do bloco. */
  .solta-veu, .solta-borda {
    position: fixed; z-index: 60; pointer-events: none;
    box-sizing: border-box;
  }
  .solta-veu {
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    border-radius: var(--radius-xl);
  }
  /* A barra grossa desenha em qual borda o bloco entra — é a diferença entre reordenar (lateral)
     e empilhar (cima/baixo), e é a única pista de que as duas coisas existem. */
  .solta-borda { border: 0 solid var(--accent); border-radius: var(--radius-xl); }
  .solta-borda[data-borda='esquerda'] { border-left-width: 4px; }
  .solta-borda[data-borda='direita'] { border-right-width: 4px; }
  .solta-borda[data-borda='cima'] { border-top-width: 4px; }
  .solta-borda[data-borda='baixo'] { border-bottom-width: 4px; }
</style>
