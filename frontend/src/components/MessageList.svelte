<script lang="ts">
  import { useSessionServer } from '../lib/sessionServer';
  import { provideFollowTail } from '../lib/followTail';
  import { agruparConversa, type ItemConversa } from '@hangar/core';
  import { toolLook } from '../lib/toolLook.svelte';
  import { tick } from 'svelte';
  import type { Snippet } from 'svelte';
  import { planDisplayText, parseContextoUso, dayStarts, waitsInQueue, holdsQueue, discardsHeld } from '@hangar/core';
  import OrqTimelineEvent from './OrqTimelineEvent.svelte';
  import ContextCard from './ContextCard.svelte';
  import SessionPlanPreview from './SessionPlanPreview.svelte';
  import * as m from '../paraglide/messages';
  import type { ChatEvent, StateEvent, AskQuestionPayload, AnswerItem, AgentRun } from '@hangar/core';
  import UserBubble from './UserBubble.svelte';
  import AssistantBubble from './AssistantBubble.svelte';
  import ToolCard from './ToolCard.svelte';
  import ToolGroup from './ToolGroup.svelte';
  import ThinkingBlock from './ThinkingBlock.svelte';
  import SkillNotice from './SkillNotice.svelte';
  import HandoffLine from './HandoffLine.svelte';
  import PensamentoVivo from './PensamentoVivo.svelte';
  import TaskRows from './TaskRows.svelte';
  import { foldTasks } from '@hangar/core';
  import { taskRows } from '../lib/taskRows.svelte';
  import { entraNoPensamento } from '../lib/pensamentoTools.svelte';
  import OptionButtons from './OptionButtons.svelte';
  import AskQuestionCard from './AskQuestionCard.svelte';
  import Spinner from './Spinner.svelte';
  import ImageBubble from './ImageBubble.svelte';
  import FileAttachment from './FileAttachment.svelte';
  import { parseImageMessage, parseFilePaths, parsePeerMessage, parseRealtimeDelegation, sentFiles } from '@hangar/core';
  import { lerRecadoOrq } from '../lib/orqRecado';
  import OrqPainelCard from './OrqPainelCard.svelte';
  import BastaoCard from './BastaoCard.svelte';
  import { lerRecadoBastao } from '../lib/bastaoRecado';
  import SubagenteCard from './SubagenteCard.svelte';
  import { lerSubagenteCodex } from '../lib/subagenteCodex';
  import { fileKind, transcriptImageUrl, uploadUrl, type FileRef } from '@hangar/core';
  import { windowStartFor, nextWindowEnd, precisaPreencher, mostrarIrPraoFim, nextAtBottom, renovarGesto } from '../lib/window';
  import * as diag from '../lib/diag';
  import { splitContextRefs, type QuoteRef } from '@hangar/core';
  import { findQuoteRange, flashQuote } from '../lib/citeSelection';

  interface Props {
    events: ChatEvent[];
    stateEvent: StateEvent | null;
    pending: { id: string; text: string; solid?: boolean }[];
    sessionName: string;
    /** Subagentes (`Agent`) rodando de verdade, pelo fold de atividade — a MESMA fonte do painel
     *  Atividade. Um Agent em background devolve `tool_result` na hora ("Async agent launched"), e
     *  pelo tool_result o cartão dizia "concluído" com o agente ainda trabalhando; a conversa
     *  seguia, o cartão subia e a sessão parecia parada. */
    agentesRodando?: AgentRun[];
    /** Clique no cartão de um subagente: abre a conversa dele (painel de Atividade, no desktop).
     *  Ausente = o cartão expande como qualquer outro. */
    onAbrirAgente?: (prompt: string | undefined, titulo: string) => void;
    dockH: number;
    codex?: boolean;
    headless?: boolean;
    plan?: {
      eventId: string | null;
      serverId?: string;
      provider: string;
      revision: string;
      desktop: boolean;
      codexPlan: string | null;
      disabled: boolean;
      onImplement: (plan: string) => Promise<void>;
      discovery?: { name: string; path: string; markdown?: string; anchor_id?: string | null } | null;
      discoveryLoading?: boolean;
      discoveryError?: string;
      onRetryDiscovery?: () => void;
      aprovacaoPendente?: boolean;
      caminho?: string | null;
    } | null;
    footer?: Snippet;
    preview?: string;
    previewMd?: boolean;   // o texto da previa e markdown cru -> a bolha renderiza
    previewFull?: boolean; // a previa e incremental (so cresce no fim) -> bolha sem o teto de 10 linhas
    previewVivo?: boolean; // deltas do proprio modelo, no ritmo real -> sem maquina de escrever
    pensamento?: string;   // raciocinio em voo (Claude sem terminal); some quando o bloco cai no transcript
    ferramenta?: { nome: string; input: Record<string, unknown> } | null;   // chamada com o pedido ainda sendo escrito
    /** `text` só no "o que mudar" do plano; a promessa diz ao cartão quando o envio acabou. */
    onSelectOption: (i: number, interactionId: string | null | undefined, text?: string) => void | Promise<void>;
    /** Múltipla escolha: envia o que já foi marcado. Ausente = sem botão de enviar. */
    onSubmitSelected?: (interactionId: string | null | undefined) => void;
    onCancel: () => void;
    // AskUserQuestion inline (desktop): quando askOpen, renderiza o card no fim da lista.
    askOpen?: boolean;
    askPayload?: AskQuestionPayload | null;
    // Stepper nativo AskUserQuestion ativo (em qualquer view). Suprime os OptionButtons crus:
    // o AskUserQuestion tambem desenha um picker TUI no pane -> sem isto os dois apareciam juntos.
    askActive?: boolean;
    onAnswer?: (answers: AnswerItem[], payload: AskQuestionPayload) => Promise<void>;
    onAskClose?: (payload: AskQuestionPayload) => void;
    /** Rolou até o topo e não há mais nada em memória — quem tem o resto é o servidor. Ausente
     *  (arquivo, board) = a lista simplesmente para onde acabou, como antes. */
    onFimDoLocal?: () => void;
    // Override da URL de imagem do transcript (ex: arquivo de conversas mortas, que nao tem sessao).
    imageUrl?: (id: string, idx: number) => string;
    // Ids de assistant_msg que substituiram um preview em tela: montam SEM animacao (swap invisivel).
    swapIds?: Set<string>;
    // Encaminhar bolha pra outra sessao (long-press/hover ↗). Ausente (ex: Archive) = sem acao.
    onForward?: (text: string) => void;
    onRunCommand?: (command: string, language?: string) => void;
    // Botao "descartar" da bolha que o backend desistiu de entregar: tira a entrada da fila
    // duravel (id CRU, sem o prefixo "queued-"). Ausente (Archive) = so o aviso.
    onDescartarFila?: (entryId: string) => void;
    // Tap no chip "de: X" de recado peer -> abre o chat da sessao remetente. Ausente = chip estatico.
    onOpenSession?: (name: string) => void;
    // Botao do cartao de orquestracao -> abre o modal de papeis. Ausente (Archive) = cartao sem acao.
    onOpenOrq?: () => void;
    /** Contador que o dono da conversa incrementa a cada CARGA de historico (pintar do cache,
     *  chegar a cauda do servidor, trocar de transcript). Cada mudanca re-ancora a janela na cauda
     *  — ver `ancoraVista`. Quem nao carrega historico (Archive, ActivitySheet) nao passa. */
    ancora?: number;
    /** Mensagem pra abrir rolada até ela (trecho escolhido na busca). */
    focoId?: string | null;
    /** Servidores MCP criados por plugin: a pele 'terminal' deixa as chamadas deles fora da dobra. */
    pluginServers?: readonly string[];
    /** Bolha `queued-` que o painel "Na fila" está mostrando: sai da conversa sem deixar buraco. */
    hiddenQueued?: (ev: ChatEvent) => boolean;
  }

  let {
    events, stateEvent, pending, sessionName, dockH, preview = '', previewMd = false, previewFull = false, previewVivo = false, pensamento = '', ferramenta = null, onSelectOption, onSubmitSelected, onCancel, agentesRodando = [], onAbrirAgente = undefined,
    askOpen = false, askPayload = null, askActive = false, onAnswer, onAskClose, onFimDoLocal,
    imageUrl, swapIds, codex = false, headless = false, plan = null, footer,
    onForward, onRunCommand, onOpenSession, onOpenOrq, onDescartarFila, ancora = 0, focoId = null, pluginServers = [], hiddenQueued
  }: Props = $props();
  const sessionServer = useSessionServer();
  // Anexo enviado que não é foto (`📎 arquivo:`): card de download, servido pela rota de uploads.
  const anexos = (files: string[]): FileRef[] => files.map((f) => ({
    path: f, name: f, kind: fileKind(f) ?? 'document', url: uploadUrl(sessionName, f, false, sessionServer()) }));

  type PlanComponentProps = {
    sessionName: string;
    serverId?: string;
    provider: string;
    revision: string;
    desktop: boolean;
    codexPlan: string | null;
    disabled: boolean;
    onImplement: (plan: string) => Promise<void>;
    discovery?: { name: string; path: string; markdown?: string; anchor_id?: string | null } | null;
    discoveryLoading?: boolean;
    discoveryError?: string;
    onRetryDiscovery?: () => void;
    aprovacaoPendente?: boolean;
    caminho?: string | null;
  };

  function planoProps(): PlanComponentProps {
    if (!plan) throw new Error('plano ausente');
    return {
      sessionName,
      serverId: plan.serverId,
      provider: plan.provider,
      revision: plan.revision,
      desktop: plan.desktop,
      codexPlan: plan.codexPlan,
      disabled: plan.disabled,
      onImplement: plan.onImplement,
      discovery: plan.discovery,
      discoveryLoading: plan.discoveryLoading,
      discoveryError: plan.discoveryError,
      onRetryDiscovery: plan.onRetryDiscovery,
      aprovacaoPendente: plan.aprovacaoPendente,
      caminho: plan.caminho,
    };
  }

  let listEl: HTMLElement | undefined = $state();
  // O usuario "gruda" no fim por padrao; ao rolar pra cima, paramos de arrastar.
  let atBottom = $state(true);
  // Rolou MUITO pra cima (mais de uma tela do fim) -> mostra o botao "ir pro fim".
  let scrolledUp = $state(false);

  // Janela de render: monta SO os ultimos WINDOW eventos (a cauda). Sessao longa/compactada (milhares de
  // linhas no .jsonl) montando tudo = tempestade de mount/layout = congela no celular. windowEnd e
  // ancorado em events.length pelo `$effect.pre` da ancora, que roda ANTES do primeiro paint -> a
  // fatia ja nasce sendo a cauda, sem montar os 5000 e so depois encolher.
  // WINDOW = botao de calibragem (ajuste no device real); tool_result e filtrado depois, entao bolhas < WINDOW.
  const WINDOW = 120;
  const PAGE = 100;            // quantos eventos antigos revelar por vez ao rolar pro topo (paginacao)
  let windowEnd = $state(0);
  let extra = $state(0);       // eventos revelados ALEM da janela padrao (cresce ao rolar pro topo)
  let piso = 0;                // quanto do `extra` a TELA precisa pra ter rolagem (ver preencherTela)

  let lastTop = 0;
  // Janela em que um evento de scroll conta como GESTO da pessoa. Roda do dedo, toque, teclado e
  // barra de rolagem passam por aqui; escrita de `scrollTop` e crescimento do conteúdo, não. É o
  // que separa "subi pra ler o histórico" (solta) de "a resposta cresceu" (continua acompanhando).
  let gestoAte = 0;
  function marcarGesto() { gestoAte = performance.now() + 400; }

  // Page Up/Down rolam uma tela (com folga), Home vai ao topo do que está carregado e End faz o
  // mesmo que o botão "ir pro fim". Marca gesto: sem isso a rolagem programada não soltava do fim.
  export function paginar(tecla: 'PageUp' | 'PageDown' | 'Home' | 'End') {
    if (!listEl) return;
    if (tecla === 'End') { extra = piso; atBottom = true; scrollToBottom(); return; }
    marcarGesto();
    const pagina = Math.max(listEl.clientHeight - 60, listEl.clientHeight / 2);
    if (tecla === 'Home') listEl.scrollTop = 0;
    else listEl.scrollBy({ top: tecla === 'PageUp' ? -pagina : pagina });
  }
  // Modal da citação: enquanto ele está aberto a lista não segue o fim (o teclado e a bandeja mudam
  // a altura do dock), e ao fechar ela volta exatamente para onde a pessoa estava lendo.
  export function freezeReading(): { top: number; atEnd: boolean } {
    // "No fim" pela geometria também: rolagem que não foi gesto (ir à citação, busca) deixa `atBottom` de pé.
    const gap = listEl ? listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight : 0;
    const p = { top: listEl?.scrollTop ?? 0, atEnd: atBottom && gap < 80 };
    atBottom = false;
    return p;
  }
  export function restoreReading(p: { top: number; atEnd: boolean }) {
    if (!listEl) return;
    if (p.atEnd) { atBottom = true; scrollToBottom(); return; }
    atBottom = false;
    listEl.scrollTop = p.top;
    lastTop = listEl.scrollTop;
  }

  function onScroll() {
    if (!listEl) return;
    const gap = listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight;
    const agora = performance.now();
    const gesto = agora < gestoAte;
    // Movimento que continua (arraste da barra, inércia do trackpad) segue sendo gesto: sem isto
    // ele expirava no meio e a lista voltava a se achar colada.
    gestoAte = renovarGesto(agora, gestoAte);
    atBottom = nextAtBottom(atBottom, listEl.scrollTop, lastTop, gap, gesto);
    lastTop = listEl.scrollTop;
    scrolledUp = gap > listEl.clientHeight; // mais de uma tela do fim = "muito pra cima" -> botao
    // Perto do topo + ainda ha eventos antigos fora da janela -> revela a proxima pagina.
    if (listEl.scrollTop < 200 && hasOlder) revealOlder();
    // Perto do topo e a memoria ACABOU: quem tem mais e o servidor. Este aviso e o que permite ao
    // Chat buscar o historico antigo so quando ele e realmente pedido, em vez de puxa-lo sempre ao
    // abrir — medido em 06/09/2026, era 1,2 MB por ENTRADA numa sessao grande, e quem entra pra ler
    // as ultimas mensagens e sair nunca chega a rolar ate aqui. Quem evita repetir e o Chat: aqui
    // nao da pra saber se ja veio tudo (a lista nao sabe o tamanho do transcript).
    if (listEl.scrollTop < 200 && !hasOlder) onFimDoLocal?.();
    if (gap < 64) sondarVazioNoFim();
  }

  // Sonda do "espaço vazio no fim" (relatado por dois usuários, nunca reproduzido): a lista rola
  // além do último conteúdo visível. Quando o fim rolável fica mais de 150px abaixo do último filho
  // pintado (descontado o padding do dock), registra UMA vez por montagem, no diário, a cauda dos
  // filhos com altura/opacidade/visibilidade — é o que separa "elemento invisível com altura" de
  // "padding errado". Sem conteúdo de conversa: só classes e números.
  let sondou = false;
  function sondarVazioNoFim() {
    if (sondou || !listEl) return;
    const inner = listEl.querySelector('.messages-inner');
    if (!inner) return;
    const filhos = Array.from(inner.children) as HTMLElement[];
    const ultimo = [...filhos].reverse().find((f) => f.getBoundingClientRect().height > 0);
    if (!ultimo) return;
    const fimConteudo = ultimo.getBoundingClientRect().bottom - listEl.getBoundingClientRect().top + listEl.scrollTop;
    const pad = parseFloat(getComputedStyle(inner).paddingBottom) || 0;
    const sobra = listEl.scrollHeight - fimConteudo - pad;
    if (sobra < 150) return;
    sondou = true;
    const cauda = filhos.slice(-6).map((f) => {
      const cs = getComputedStyle(f);
      return `${f.classList[0] ?? f.tagName}:${Math.round(f.getBoundingClientRect().height)}/${cs.opacity}/${cs.visibility}`;
    }).join(' ');
    // Primeira captura (10/09/2026): os filhos do inner estavam todos visíveis e o inner acabava
    // onde devia — o que esticava a rolagem ficava FORA da caixa dele. Então lista quem, dentro
    // da lista, tem a base abaixo do fim do inner (transform e posição incluídos, que são os dois
    // jeitos de um descendente estender a área rolável sem mudar a altura do pai).
    const topo = listEl.getBoundingClientRect().top - listEl.scrollTop;
    const fimInner = inner.getBoundingClientRect().bottom - topo;
    const alem = Array.from(listEl.querySelectorAll<HTMLElement>('*'))
      .map((e) => ({ e, base: e.getBoundingClientRect().bottom - topo }))
      .filter(({ base }) => base > fimInner + 64)
      .sort((a, b) => b.base - a.base)
      .slice(0, 5)
      .map(({ e, base }) => {
        const cs = getComputedStyle(e);
        // `language-<x>` de cerca de código carrega texto da conversa: só classe nossa entra.
        const cls = e.classList[0] ?? '-';
        const nome = /^language-/.test(cls) ? 'code' : cls;
        return `${e.tagName.toLowerCase()}.${nome}@${Math.round(base)}/${cs.position}/${cs.transform === 'none' ? '-' : 't'}`;
      }).join(' ');
    diag.registrar({ evento: 'chat.vazio_no_fim', nivel: 'aviso', tela: 'chat', sessao: sessionName,
                     detalhe: `sobra=${Math.round(sobra)} pad=${Math.round(pad)} sh=${listEl.scrollHeight} inner=${Math.round(inner.getBoundingClientRect().height)} fimInner=${Math.round(fimInner)} ${cauda} | alem: ${alem || 'nenhum-com-caixa (margem/padding/overflow sem elemento proprio)'}` });
  }

  // Janela curta demais pra rolar (rajada de tool calls colapsada em linhas de grupo) -> revela
  // pagina por pagina ATE dar pra rolar. Sem isto a paginacao pra cima depende do `onscroll`, que
  // numa lista sem rolagem nunca dispara: o historico existe e o chat parece nao ter nada acima.
  // ponytail: laco simples — cada volta revela uma PAGE; para quando da pra rolar ou quando acaba o
  // historico. `extra` parado depois de um reveal SO acontece com hasOlder falso (o reveal em voo e
  // esperado, nao ignorado — ver revealOlder), entao a saida aqui nunca e "desisti calado".
  async function preencherTela() {
    while (listEl && precisaPreencher(listEl.scrollHeight, listEl.clientHeight, hasOlder)) {
      const antes = extra;
      await revealOlder();
      if (extra === antes) return;
      // Piso do descarte: o que foi revelado AQUI e o minimo pra tela ter rolagem. Voltar pro fim
      // pode jogar fora o que o usuario paginou a mao, nunca isto — senao a lista volta a nao rolar
      // e os dois ficam se revezando (revela, descarta, revela).
      piso = extra;
    }
    // Memória esgotada e a tela AINDA não rola (rajada de tools colapsada em linhas de grupo):
    // o `onscroll` nunca vai disparar, então o pedido ao servidor sai daqui. O Chat ignora
    // quando já trouxe tudo.
    if (listEl && !hasOlder && listEl.scrollHeight - listEl.clientHeight <= 64) onFimDoLocal?.();
  }

  // Reveal em voo: o chamador novo ESPERA o que ja esta rodando, em vez de virar no-op. Com no-op,
  // o preencherTela do chamador novo lia `extra` parado e entendia como "acabou o historico" — saia
  // calado deixando o chat sem nada acima, que e exatamente o bug que ele existe pra consertar. E o
  // effect de auto-scroll dispara em rajada (o preview muda a cada ~150ms), entao a colisao e o caso
  // normal, nao o raro.
  let emVoo: Promise<void> | null = null;
  function revealOlder(): Promise<void> {
    if (emVoo) return emVoo;
    if (!listEl || !hasOlder) return Promise.resolve();
    emVoo = (async () => {
      try {
        // Preserva a posicao de leitura: o conteudo cresce PRA CIMA (prepend); mede a altura antes,
        // revela, e empurra o scrollTop pelo delta -> a tela nao "pula" pro topo.
        const prevH = listEl!.scrollHeight;
        const prevTop = listEl!.scrollTop;
        extra += PAGE;
        await tick();
        if (listEl) listEl.scrollTop = prevTop + (listEl.scrollHeight - prevH);
      } finally {
        // Dentro do async: roda ANTES da promise resolver, entao quem estava esperando ja acorda
        // com o slot livre e a volta seguinte do laco revela de verdade em vez de pegar o em-voo velho.
        emVoo = null;
      }
    })();
    return emVoo;
  }

  // tool_use_id -> tool_result, INCREMENTAL: `events` e append-only na pratica (replaces do replay
  // repetem o mesmo conteudo; encolheu = reset//clear -> refaz do zero). Reconstruir o Map inteiro a
  // cada evento era O(n) por mensagem. Devolve um wrapper NOVO por rodada (notifica o template; o
  // Map interno persiste) — entradas de transcript antigo pos-reset ficam orfas no Map, inofensivas.
  let _trMap = new Map<string, ChatEvent>();
  let _trLen = 0;
  // tool_use_id -> tool_use, pelo mesmo padrão: quem precisa achar o lançamento de um Agent
  // rodando não pode varrer `events` inteiro a cada evento.
  let _tuMap = new Map<string, ChatEvent>();
  const toolResults = $derived.by(() => {
    if (events.length < _trLen) { _trMap = new Map(); _tuMap = new Map(); _trLen = 0; }
    for (let i = _trLen; i < events.length; i++) {
      const ev = events[i];
      if (ev.kind === 'tool_result' && ev.tool_use_id) _trMap.set(ev.tool_use_id, ev);
      else if (ev.kind === 'tool_use' && ev.tool_use_id) _tuMap.set(ev.tool_use_id, ev);
    }
    _trLen = events.length;
    return { get: (id: string) => _trMap.get(id), tool_use: (id: string) => _tuMap.get(id) };
  });

  // Ids presentes no MOMENTO do mount = historico. Bubble de historico NAO anima: a paginacao pra
  // cima (revealOlder) e o re-ancorar da janela REMONTAM eventos antigos — sem isto, mensagem de
  // ontem entrava com fade/slide como se fosse nova (historico "piscando"). So evento que CHEGA
  // com a tela aberta anima. Snapshot do valor INICIAL de proposito (nao reativo).
  // svelte-ignore state_referenced_locally
  const histIds = new Set(events.map((e) => e.id));

  // O Chat carrega em dois tempos: a cauda pinta a tela e o historico antigo entra depois, POR
  // CIMA de `events` (prepend). `windowEnd` e indice ABSOLUTO -> sem corrigir aqui, a fatia visivel
  // escorregaria pra outro trecho da conversa e o usuario perderia o ponto de leitura. Somar o
  // tamanho do prepend mantem a MESMA fatia montada: nada remonta e o scrollTop nao se mexe.
  // $effect.pre (e nao $effect) porque roda ANTES do DOM: a fatia errada nunca chega a ser montada.
  // Os que entraram sao historico -> vao pro histIds, senao apareceriam com animacao de mensagem
  // nova quando a paginacao pra cima os revelasse.
  // svelte-ignore state_referenced_locally
  let headId: string | undefined = events[0]?.id;
  // Carga de historico: a janela volta pra cauda, sem perguntar por onde o scroll anda. Comeca em
  // -1 pra a PRIMEIRA passagem tambem ancorar — e ela roda antes do primeiro paint, entao a fatia
  // ja nasce certa. Isto e o que faltava quando a tela era pintada de um cache antes do fetch: o
  // unico caminho que avancava `windowEnd` era o effect de auto-scroll, que congela de proposito
  // com `atBottom` falso — a cauda recem-chegada ficava fora da fatia e a resposta nao aparecia,
  // com o sintoma de sempre ("so sair da conversa e voltar resolvia"). Numa carga ninguem rolou
  // ainda: nao ha ponto de leitura a preservar, e `atBottom` volta a true pra o auto-scroll
  // reencostar no fim.
  let ancoraVista = -1;
  $effect.pre(() => {
    if (ancora !== ancoraVista) {
      ancoraVista = ancora;
      headId = events[0]?.id;
      windowEnd = events.length;
      extra = 0;
      piso = 0;
      atBottom = true;
      return;
    }
    const first = events[0]?.id;
    if (first === headId) return;
    const grew = headId === undefined ? -1 : events.findIndex((e) => e.id === headId);
    if (grew > 0) {
      for (let i = 0; i < grew; i++) histIds.add(events[i].id);
      windowEnd += grew;
    } else if (windowEnd > events.length) {
      // O topo antigo SUMIU da lista (findIndex = -1): o appendTail re-ancorou tudo na cauda nova
      // depois de um background longo, ou o transcript trocou. windowEnd e ABSOLUTO -> ficaria
      // apontando pra alem do fim do array. O slice clampa, mas por um frame a fatia sai errada,
      // e depender do effect de auto-scroll (nextWindowEnd) consertar no ciclo seguinte e depender
      // de um effect que nem sabe deste. Clampa aqui, com a MESMA regra dele.
      windowEnd = events.length;
    }
    headId = first;
  });

  // Renderiza so tool_use (tool_result vira card) e SO dentro da janela [windowEnd-WINDOW, windowEnd].
  // Fatiamos o array CRU por indice ANTES de filtrar -> windowEnd/length sao indices crus; filtrar a
  // fatia mantem o {#each} keyed (ev.id) valido. toolResults (acima) segue sobre o array INTEIRO, entao
  // um tool_use na janela ainda resolve seu result.
  // Inicio da janela = windowEnd - (WINDOW + extra): por padrao so a cauda; cada reveal cresce `extra`,
  // revelando uma pagina de eventos MAIS ANTIGOS (paginacao pra cima). Os antigos JA estao em `events`
  // (o /history carrega tudo) -> revelar e so expandir a fatia, sem chamada ao backend.
  const windowStart = $derived(windowStartFor(windowEnd, WINDOW + extra));
  const hasOlder = $derived(windowStart > 0);   // ainda ha eventos fora da janela (acima)?
  // Chegou mensagem que a janela CONGELADA nao mostra. `atBottom` falso congela a janela de
  // proposito (quem esta lendo historico nao pode ser arrastado), mas ate 25/08/2026 a unica saida
  // era o botao "ir pro fim", que so aparecia com `scrolledUp` — mais de UMA TELA do fim. Entre os
  // 64px do `atBottom` e essa tela inteira havia uma faixa morta: o chat parava de atualizar, sem
  // nada na tela dizendo isso, e a unica saida era sair da conversa e voltar (relatado ao vivo, com
  // a prevía do turno ainda correndo — ou seja, conexao boa e lista muda). Agora quem manda na
  // saida e ISTO, nao a distancia rolada.
  const temNovasEscondidas = $derived(windowEnd < events.length);
  const visibleEvents = $derived(
    events.slice(windowStart, windowEnd).filter(ev => ev.kind !== 'tool_result' && !hiddenQueued?.(ev))
  );

  // Agrupa RUNS de tool_use consecutivos (sem texto no meio) num card recolhível — uma sessao de
  // exploracao (dezenas de Read/Bash/grep) vira uma linha só em vez de encher a lista. A regra
  // (grupo de 3+, pensamento que engole a busca, chave única) mora no core, compartilhada com o app
  // nativo; aqui sobra só a cápsula de tarefas, que é da PWA.
  type RenderItem = ItemConversa | { type: 'tasks'; id: string };

  // Chamada feita NO MEIO do raciocínio pode ficar escondida dentro do bloco recolhido, em vez de
  // card solto: no app do Claude a busca só aparece quando você abre o pensamento, porque foi ali
  // que ela aconteceu. QUANTO entra é escolha da pessoa (Aparência → O que entra no pensamento) —
  // ver lib/pensamentoTools, que também guarda o porquê de o padrão ser só a busca.

  // Lista de tarefas do agente, dobrada do fluxo INTEIRO (não só da janela visível): o TaskCreate
  // que nomeou a tarefa pode ter rolado pra fora da janela enquanto o TaskUpdate que a concluiu
  // está na tela. Só calcula com a chave ligada — desligada, custo zero.
  const tarefas = $derived(
    taskRows.ativo ? foldTasks(events, (id) => toolResults.get(id)) : []
  );
  // Só a sessão do orquestrador traz `orq`; o separador de dia abre no primeiro evento de cada dia.
  const orqDays = $derived(events.some((e) => e.orq) ? dayStarts(events.filter((e) => e.orq)) : new Map<string, number>());
  const EH_TASK = (n?: string | null) => n === 'TaskCreate' || n === 'TaskUpdate';

  const renderItems = $derived.by(() => {
    // Com a chave ligada, a chamada de tarefa sai da lista como LINHA e a cápsula ocupa o lugar
    // dela — senão a mesma tarefa apareceria duas vezes (a linha crua e a cápsula). Desligada,
    // nada muda: elas seguem como tool_use normal.
    const ehTask = (ev: ChatEvent) => taskRows.ativo && ev.kind === 'tool_use' && EH_TASK(ev.tool_name);
    // A cápsula fica ONDE a última chamada aconteceu, no meio da conversa, e não colada no fim:
    // presa no rodapé ela se descolava do ponto de uso e ainda escorregava pra baixo a cada
    // mensagem nova. Âncora = o evento NÃO-task imediatamente anterior à última chamada de tarefa;
    // a cápsula entra logo depois do item que contém esse evento (ou no topo, se não houver).
    // `temTask` = a janela VISÍVEL contém alguma chamada de tarefa. As tarefas são dobradas do
    // fluxo inteiro, então sem esse teste a cápsula aparecia mesmo em janela sem task nenhuma — e
    // ali, sem âncora, ela ia parar ACIMA da mensagem mais antiga da tela.
    let ancora: string | null = null;
    let temTask = false;
    for (let i = visibleEvents.length - 1; i >= 0; i--) {
      if (!ehTask(visibleEvents[i])) continue;
      temTask = true;
      for (let j = i - 1; j >= 0; j--) if (!ehTask(visibleEvents[j]) && visibleEvents[j].kind !== 'tool_result') { ancora = visibleEvents[j].id; break; }
      break;
    }
    const base: RenderItem[] = agruparConversa(visibleEvents.filter((ev) => !ehTask(ev)), {
      entraNoPensamento,
      // Pele 'terminal': toda sequência é grupo, para a linha dobrada somar e contar até uma chamada só.
      groupMin: toolLook.look === 'terminal' ? 1 : undefined,
    });
    if (taskRows.ativo && tarefas.length && temTask) {
      const contem = (it: RenderItem) => it.type === 'event' || it.type === 'tool' ? it.id === ancora : it.type === 'group' ? it.tools.some((t) => t.id === ancora) : it.type === 'pensamento' ? it.eventos.some((e) => e.id === ancora) : false;
      const pos = ancora ? base.findIndex(contem) : -1;
      base.splice(pos + 1, 0, { type: 'tasks', id: 'tasks-vivas' });
    }
    return base;
  });

  // Claude trabalhando? -> msgs da fila durável (id "queued-") ficam atenuadas (= na fila).
  const working = $derived(stateEvent?.state === 'working');
  // ids dos tool_use de Agent ainda rodando: o cartão deles fica "Executando…" mesmo com o
  // tool_result do lançamento em background já gravado.
  const agentesRodandoIds = $derived(new Set(agentesRodando.map((a) => a.id)));
  const agentesEsperandoIds = $derived(new Set(agentesRodando.filter((a) => a.waiting).map((a) => a.id)));
  const resultadoDe = (id: string) => (agentesRodandoIds.has(id) ? undefined : toolResults.get(id));
  // O tool_use de cada Agent rodando: o cartão dele fica GRUDADO no fim da conversa até terminar,
  // em vez de subir com as mensagens seguintes (decisão do usuário).
  const cartoesRodando = $derived.by(() => {
    if (!agentesRodandoIds.size) return [] as ChatEvent[];
    return [...agentesRodandoIds].map((id) => toolResults.tool_use(id)).filter((e): e is ChatEvent => !!e);
  });

  // Auto-scroll APENAS quando ja estamos no fim. NAO depende de stateEvent (o tick do cronometro/status
  // atualiza stateEvent toda hora e arrastaria o scroll-up do usuario).
  $effect(() => {
    const len = events.length;
    void pending.length;
    void dockH; // composer cresceu (anexo/multilinha) -> re-scrolla pra ultima msg limpar o glass
    void preview; // preview cresce token a token -> acompanha o fundo enquanto o usuario esta colado
    void cartoesRodando.length; // Agent começou a rodar sem evento novo: o bloco grudado nasce no fim
    // Mantem a janela: encolheu (reset/clear) re-ancora na cauda; colado no fim acompanha a cauda
    // (remonta o topo SO com o usuario no fundo = sem pulo); rolado pra cima congela. Termina: ao
    // escrever windowEnd=len o effect re-roda e nextWindowEnd vira no-op.
    const next = nextWindowEnd(atBottom, len, windowEnd);
    if (next !== windowEnd) windowEnd = next;
    // De volta ao fim (live): descarta o que foi paginado A MAO, pra limitar o mount count de novo —
    // mas NUNCA abaixo do `piso`, que e o que a tela precisa pra ter rolagem. Zerar reto (o que este
    // codigo fazia) quebrava numa lista que so rola PORQUE foi revelada: ali `atBottom` e verdade o
    // tempo todo (a folga de 64px nunca e vencida), entao o reset desfazia o preencherTela a cada
    // evento e os dois se revezavam — revela 100, descarta 100, revela 100.
    if (atBottom && extra > piso) extra = piso;
    if (!atBottom) return;
    tick().then(() => { scrollToBottom(); preencherTela(); });
  });

  // Alarga a janela até o evento e solta o fim, senão o auto-scroll puxaria a tela de volta pra
  // cauda; `then` roda no quadro seguinte, com o evento já montado. `false` = fora do carregado.
  function revealEvent(id: string, then: () => void): boolean {
    const i = events.findIndex((e) => e.id === id);
    if (i < 0) return false;
    atBottom = false;
    if (i < windowStart) extra += windowStart - i + 10;
    tick().then(() => requestAnimationFrame(then));
    return true;
  }

  // Abre no trecho da busca.
  let alvoEl: HTMLElement | undefined = $state();
  let focoAplicado: string | null = null;
  $effect(() => {
    const id = focoId;
    if (!id || id === focoAplicado || !windowEnd) return;
    if (revealEvent(id, () => alvoEl?.scrollIntoView({ block: 'start' }))) focoAplicado = id;
  });

  // Toque numa citação: rola até a resposta de origem e realça o trecho. Origem fora do histórico
  // carregado (ou de outra conversa): nada acontece.
  function goToQuote(ref: QuoteRef) {
    if (!ref.source || !listEl) return;
    revealEvent(ref.source, () => {
      const target = [...(listEl?.querySelectorAll<HTMLElement>('[data-cite-source]') ?? [])]
        .find((el) => el.dataset.citeSource === ref.source);
      if (!target) return;
      // Rola até o parágrafo do trecho, não até a bolha: resposta mais alta que a tela o deixaria fora.
      const range = findQuoteRange(target, ref);
      (range?.startContainer.parentElement ?? target).scrollIntoView({ block: 'center', behavior: 'smooth' });
      if (range) flashQuote(target, range);
    });
  }

  // Página viva mudou de altura: quem estava no fim continua no fim.
  provideFollowTail(() => { if (atBottom) tick().then(scrollToBottom); });

  let rafScroll = 0;
  function scrollToBottom() {
    // Coalesce as escritas num rAF: o preview muda a cada ~150ms (e ate token a token), e uma
    // escrita scrollTop=scrollHeight por chunk = tempestade de layout/repaint sincrono = trepidacao
    // (e pressao de repaint que vira bloco preto no iOS). Um rAF + pular quando ja esta no alvo corta isso.
    if (!listEl) return;
    cancelAnimationFrame(rafScroll);
    rafScroll = requestAnimationFrame(() => {
      // A pessoa pode ter subido entre o effect e este quadro: não puxa de volta.
      if (!listEl || !atBottom) return;
      const target = listEl.scrollHeight - listEl.clientHeight;
      if (Math.abs(listEl.scrollTop - target) > 2) listEl.scrollTop = target;
      sondarVazioNoFim();
    });
  }
</script>

<!-- O que o SendUserFile mandou fica à vista abaixo da chamada, com o trecho aberto ou fechado: é a razão da chamada. -->
{#snippet sent(calls: ChatEvent[])}
  {@const refs = calls.flatMap((ev) => sentFiles(ev)).filter((r, i, all) => all.findIndex((o) => o.path === r.path) === i)}
  {#if refs.length}<FileAttachment {sessionName} {refs} />{/if}
{/snippet}

<section
  class="message-list"
  style="--dock-h: {dockH}px"
  bind:this={listEl}
  onscroll={onScroll}
  onwheel={marcarGesto}
  ontouchmove={marcarGesto}
  onpointerdown={marcarGesto}
  onkeydown={marcarGesto}
  aria-label={m.msg_aria_mensagens()}
>
  <div class="messages-inner">
    {#each renderItems as item (item.id)}
      {#if focoId && item.id === focoId}
        <div class="alvo-busca" bind:this={alvoEl}>{m.busca_trecho_aqui()}</div>
      {/if}
      {#if item.type === 'tasks'}
        <TaskRows tasks={tarefas} />
      {:else if item.type === 'group'}
        <ToolGroup tools={item.tools} toolResults={{ get: resultadoDe }} {sessionName} {pluginServers} animate={!histIds.has(item.tools[0].id)} />
        {@render sent(item.tools)}
        {#if plan?.eventId && item.tools.some((tool) => tool.id === plan?.eventId)}
          <SessionPlanPreview {...planoProps()} />
        {/if}
      {:else if item.type === 'pensamento'}
        <ThinkingBlock eventos={item.eventos} />
        {@render sent(item.eventos)}
      {:else}
        {@const ev = item.ev}
        {#if ev.kind === 'user_msg' && (ev.text || ev.image_count)}
        {@const img = ev.text ? parseImageMessage(ev.text) : null}
        <!-- `img` com filenames VAZIO acontece quando o agente absorveu a unica foto como anexo real
             (some o path, fica o marcador): ali a legenda limpa ainda serve, mas uma ImageBubble sem
             nenhuma miniatura nao — por isso os ramos abaixo exigem `imgFotos`, e so o ramo do
             image_count (que traz a foto do transcript) usa o `img` sozinho. -->
        {@const imgFotos = img && (img.filenames.length || img.files.length) ? img : null}
        {@const peer = ev.text ? parsePeerMessage(ev.text) : null}
        {@const voice = ev.text ? parseRealtimeDelegation(ev.text) : null}
        {@const shownText = peer ? peer.text : ev.text ?? ''}
        {@const forwardText = voice?.input ?? shownText}
        {@const orq = peer?.scope === 'panel' ? lerRecadoOrq(peer.text) : null}
        <!-- O kick-off da passagem NÃO passa pelo parsePeerMessage: o prefixo dele é
             `[hangar: passagem de bastão]`, e ler "passagem de bastão" como nome de remetente
             desenharia um chip "de: passagem de bastão" que não é sessão nenhuma. -->
        {@const bastao = ev.text ? lerRecadoBastao(ev.text) : null}
        <!-- Notificação de subagente do Codex: ele a grava como mensagem de USER, então sem
             cartão ela sai como bolha tua com o envelope e o JSON cru. -->
        {@const sub = ev.text ? lerSubagenteCodex(ev.text) : null}
        {#if ev.image_count}
          <!-- Imagem(ns) colada(s) no TERMINAL: thumbnail buscado lazy do .jsonl (base64). Quando a
               msg veio do APP (tem "📎 imagem: <path>"), a legenda entra LIMPA e as fotos enviadas
               entram junto: o Claude Code so absorve a ULTIMA como anexo real e deixa as outras como
               path escrito — sem isto a bolha que fica no chat mostra os caminhos em texto cru. -->
          <!-- Path escrito para TODAS as fotos (marcadores == filenames): as últimas `image_count`
               já vêm do transcript — mostrar as duas fontes duplicava cada imagem (medido 14/09). -->
          {@const enviadas = img
            ? (img.marcadores === img.filenames.length
                ? img.filenames.slice(0, Math.max(0, img.filenames.length - ev.image_count))
                : img.filenames)
            : []}
          {@const doTranscript = Array.from({ length: ev.image_count }, (_, i) => imageUrl ? imageUrl(ev.id, i) : transcriptImageUrl(sessionName, ev.id, i, sessionServer()))}
          {@const srcs = [...enviadas.map((f) => uploadUrl(sessionName, f, false, sessionServer())), ...doTranscript]}
          {@const thumbs = [...enviadas.map((f) => uploadUrl(sessionName, f, false, sessionServer(), 192)), ...doTranscript]}
          {#if peer}
            <!-- Recado de sessao-irma COM captura: continua sendo recado (chip "de: X", markdown),
                 so que com as miniaturas em cima. Sem este ramo a foto vencia e o recado saia
                 como bolha tua, com o "[de: X]" cru no texto. -->
            <UserBubble text={peer.text} ts={ev.ts} from={peer.from} scope={peer.scope} {srcs}
                        onForward={onForward ? () => onForward(forwardText) : null}
                        onOpenPeer={onOpenSession ? () => onOpenSession(peer.from) : null} />
          {:else}
            <ImageBubble caption={img ? img.caption : ev.text ?? ''} {srcs} {thumbs} files={anexos(img?.files ?? [])} onQuoteClick={goToQuote} />
          {/if}
        {:else if ev.id.startsWith('queued-') || ev.id.startsWith('held:')}
          <!-- Msg da fila durável ("queued-") ou recado preso em entrega bloqueada ("held:", o
               harness registrou o texto de um UserPromptSubmit que hook barrou e o agente NUNCA
               recebeu). As duas seguem atenuadas/aceitas pela mesma regra; `desistiu` = texto que
               nao chegou ao agente (fila: a TUI engoliu as teclas; held: o hook barrou). Sem esta
               linha a bolha perdida acendia solida igual a uma aceita e o usuario ficava achando
               que mandou — falha tem que aparecer, nao sumir. -->
          <!-- Atenua só o que ainda espera a vez: sem terminal, a já entregue ao processo não está na fila. -->
          <div class="queued-row" class:dim={working && !ev.desistiu
            && (ev.id.startsWith('held:') || waitsInQueue(ev, codex ? 'codex' : null, headless))}>
            {#if imgFotos}
              <ImageBubble caption={imgFotos.caption} files={anexos(imgFotos.files)} onQuoteClick={goToQuote} srcs={imgFotos.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer()))}
                           thumbs={imgFotos.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer(), 192))} />
            {:else if bastao}
              <!-- O kick-off da passagem chega SEMPRE por aqui: quem o entrega é a fila durável, e
                   não o terminal. Sem este ramo o cartão só existiria no caso que nunca acontece. -->
              <BastaoCard recado={bastao} cru={ev.text ?? ''} ts={ev.ts} {sessionName}
                          onAbrirOrigem={onOpenSession ? () => onOpenSession(bastao.origem) : null} />
            {:else}
              <UserBubble text={shownText} ts={ev.ts} from={peer?.from} scope={peer?.scope} onQuoteClick={goToQuote}
                          onForward={onForward ? () => onForward(forwardText) : null}
                          onOpenPeer={peer && onOpenSession ? () => onOpenSession(peer.from) : null} />
            {/if}
            {#if ev.desistiu}
              <div class="queued-perdida">
                <p role="status">{m.msg_nao_chegou_reenvie()}</p>
                <!-- Fora do role=status (região viva não leva controle). Só a fila durável tem id
                     pra descartar; a "held:" é registro do hook, não entrada. -->
                {#if onDescartarFila && ev.id.startsWith('queued-')}
                  <button type="button" class="queued-descartar" onclick={() => onDescartarFila(ev.id.slice('queued-'.length))}>{m.msg_descartar_perdida()}</button>
                {/if}
              </div>
              {#if ev.hook_error}
                <div class="hook-erro">
                  <p>{m.msg_barrado_por_hook()}</p>
                  <pre>{ev.hook_error}</pre>
                </div>
              {/if}
            {:else if holdsQueue(ev, stateEvent?.problema)}
              <!-- Entregue sem prova: segura a fila até a pessoa descartar ou o prazo do servidor vencer. -->
              <div class="queued-perdida">
                <p role="status">{m.msg_entrega_sem_prova()}</p>
                {#if onDescartarFila && discardsHeld(ev, stateEvent?.problema)}
                  <button type="button" class="queued-descartar" onclick={() => onDescartarFila(ev.id.slice('queued-'.length))}>{m.msg_descartar_perdida()}</button>
                {/if}
              </div>
            {/if}
          </div>
        {:else if sub}
          <SubagenteCard {sub} cru={ev.text ?? ''} ts={ev.ts} />
        {:else if imgFotos}
          <ImageBubble caption={imgFotos.caption} files={anexos(imgFotos.files)} onQuoteClick={goToQuote} srcs={imgFotos.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer()))}
                           thumbs={imgFotos.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer(), 192))} />
        {:else if bastao}
          <!-- Passagem de bastão: cartão com os dois passos e os dois avisos do kick-off. O recado
               inteiro continua no bloco fechado do cartão. -->
          <BastaoCard recado={bastao} cru={ev.text ?? ''} ts={ev.ts} {sessionName}
                      onAbrirOrigem={onOpenSession ? () => onOpenSession(bastao.origem) : null} />
        {:else if orq}
          <!-- Recado do modal de orquestração: cartão em vez de doze linhas de prosa. O texto cru
               continua no bloco fechado do cartão — o parse é leitura, não substituição. -->
          <OrqPainelCard recado={orq} cru={shownText} ts={ev.ts} onAbrirPainel={onOpenOrq ?? null} />
        {:else}
          <UserBubble text={shownText} ts={ev.ts} animate={!histIds.has(ev.id)} from={peer?.from} scope={peer?.scope} onQuoteClick={goToQuote}
                      onForward={onForward ? () => onForward(forwardText) : null}
                      onOpenPeer={peer && onOpenSession ? () => onOpenSession(peer.from) : null} />
          <!-- Caminho citado DENTRO de uma citação é da resposta de origem, não anexo desta mensagem. -->
          {#if forwardText}{@const fr = parseFilePaths(splitContextRefs(forwardText)?.typed ?? forwardText)}{#if fr.length}<FileAttachment {sessionName} refs={fr} />{/if}{/if}
        {/if}
      {:else if ev.kind === 'assistant_msg' && ev.text}
        {@const ctxUso = parseContextoUso(ev.text)}
        {#if ctxUso}
          <ContextCard dados={ctxUso} texto={ev.text} />
        {:else}
        <AssistantBubble text={codex ? planDisplayText(ev.text) : ev.text} ts={ev.ts} {sessionName} sourceId={ev.id}
                         animate={!histIds.has(ev.id) && !swapIds?.has(ev.id)}
                         onForward={onForward ? () => onForward(ev.text ?? '') : null} {onRunCommand} />
        {/if}
        {#if plan?.eventId === ev.id}
          <SessionPlanPreview {...planoProps()} />
        {/if}
        {:else if ev.kind === 'handoff'}
          <HandoffLine handoff={ev.handoff} />
        {:else if ev.kind === 'notice'}
          <!-- Código conhecido vira frase do idioma da tela; desconhecido mostra o que veio, pra um
               aviso novo do harness não sumir calado. -->
          {#if ev.orq}
            <OrqTimelineEvent {ev} dayTs={orqDays.get(ev.id)} />
          {:else if ev.text === 'hook_prompt' || ev.text === 'hook_failed'}
            <div class="notice notice-hook">
              <p>{ev.text === 'hook_failed' ? m.notice_hook_failed() : m.notice_hook_prompt()}</p>
              {#if ev.hook_error}<p class="notice-hook-texto">{ev.hook_error}</p>{/if}
            </div>
          {:else if ev.text === 'skill_loaded' && ev.skill}
            <SkillNotice skill={ev.skill} />
          {:else}
          <p class="notice">{ev.text === 'interrupted' || ev.text === 'turn_aborted'
            ? m.notice_interrupted()
            : ev.text === 'compacted' ? m.notice_compacted() : ev.text}</p>
          {/if}
        {:else if ev.kind === 'tool_use' && agentesRodandoIds.has(ev.tool_use_id ?? '')}
          <!-- Agent rodando: o cartão dele está grudado no fim; aqui ficaria em dobro. -->
        {:else if ev.kind === 'tool_use'}
          <ToolCard event={ev} result={resultadoDe(ev.tool_use_id ?? '') ?? null} {sessionName} animate={!histIds.has(ev.id)} {onAbrirAgente} />
          {@render sent([ev])}
          {#if plan?.eventId === ev.id}
            <SessionPlanPreview {...planoProps()} />
          {/if}
        {/if}
      {/if}
    {/each}

    {#if plan?.provider === 'claude' && !plan.eventId && plan.discoveryError}
      <SessionPlanPreview {...planoProps()} />
    {/if}

    {#if pensamento}
      <PensamentoVivo texto={pensamento} />
    {/if}

    {#if ferramenta}
      <ToolCard event={{ kind: 'tool_use', id: 'ferramenta-viva', tool_name: ferramenta.nome, tool_input: ferramenta.input }}
                result={null} {sessionName} escrevendo />
    {/if}

    {#if preview}
      <AssistantBubble text={codex ? planDisplayText(preview) : preview} ts={undefined} {sessionName} preview md={previewMd} full={previewFull} vivo={previewVivo}
                       streaming={stateEvent?.state === 'working'} />
    {/if}

    {#if stateEvent?.state === 'working' && !pensamento && !ferramenta}
      <Spinner label={stateEvent.label} />
    {/if}

    {#if cartoesRodando.length}
      <!-- Subagente em background trabalhando com a sessão "parada": o cartão dele fica grudado
           aqui no fim, em "Executando…", até o fim de verdade (task-notification) — o de cima já
           subiu com a conversa e a sessão parecia ociosa. -->
      <div class="agentes-rodando" aria-live="polite">
        {#each cartoesRodando as ev (ev.id)}
          <ToolCard event={ev} result={null} {sessionName} animate={false} {onAbrirAgente}
                    esperando={agentesEsperandoIds.has(ev.tool_use_id ?? '')} />
        {/each}
      </div>
    {/if}

    {#each pending as p (p.id)}
      {@const pimg0 = parseImageMessage(p.text)}
      {@const pimg = pimg0 && (pimg0.filenames.length || pimg0.files.length) ? pimg0 : null}
      <div class="pending-bubble" class:solid={p.solid}>
        {#if pimg}
          <ImageBubble caption={pimg.caption} files={anexos(pimg.files)} onQuoteClick={goToQuote} srcs={pimg.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer()))}
                       thumbs={pimg.filenames.map((f) => uploadUrl(sessionName, f, false, sessionServer(), 192))} />
        {:else}
          <UserBubble text={p.text} ts={undefined} onQuoteClick={goToQuote} />
        {/if}
      </div>
    {/each}

    {#if stateEvent?.state === 'awaiting_input' && stateEvent.question && !askActive}
      <OptionButtons
        question={stateEvent.question}
        options={stateEvent.options ?? []}
        interactionId={stateEvent.interaction_id}
        planReview={!!stateEvent.claude_plan_pending}
        onSelect={onSelectOption}
        onSubmit={onSubmitSelected}
        onCancel={onCancel}
      />
    {/if}

    {@render footer?.()}

    {#if askOpen && askPayload && onAnswer}
      <AskQuestionCard
        open={askOpen}
        payload={askPayload}
        onSubmit={onAnswer}
        onClose={onAskClose ?? (() => {})}
        {sessionName}
      />
    {/if}
  </div>
</section>

{#if mostrarIrPraoFim(scrolledUp, windowEnd, events.length)}
  <!-- Botao "ir pro fim": aparece so quando rolou muito pra cima. Ao tocar, volta pra cauda E
       descarta a paginacao revelada -> nao fica montando paginas antigas que nao precisam. Volta ao
       `piso`, nao a zero: abaixo dele a lista deixa de ter rolagem e o preencherTela reveria tudo
       de novo no mesmo instante (pisca a lista inteira por nada). -->
  <button
    class="to-bottom"
    class:tem-novas={temNovasEscondidas}
    style="bottom: calc({dockH}px + var(--space-3))"
    onclick={() => { extra = piso; atBottom = true; scrollToBottom(); }}
    aria-label={temNovasEscondidas ? m.msg_novas_abaixo() : m.msg_ir_ultima()}
  >
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor"
         stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6" /></svg>
  </button>
{/if}

<style>
  .alvo-busca {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--accent);
    scroll-margin-top: var(--space-6);
  }
  .alvo-busca::before, .alvo-busca::after {
    content: '';
    flex: 1;
    height: 1px;
    background: var(--accent-dim);
  }
  /* `.message-list` e `.messages-inner` são alcançados de fora: o painel de Atividade embute esta
     lista para mostrar a conversa de um subagente e precisa anular, com `!important`, a reserva da
     coluna de contexto (o padding-direito que o Chat aplica) e o teto da coluna de leitura — numa
     caixa estreita as duas somadas esmagavam o texto até uma letra por linha. Renomear estas duas
     classes faz aquele CSS parar de casar em SILÊNCIO: sem erro de build, só o texto ilegível.
     Se renomear, acerte junto o `.sub-chat :global(...)` do ActivitySheet.svelte. */
  .message-list {
    flex: 1;
    /* flex column + margin-top:auto no inner = conversa CURTA nasce colada em cima do composer e
       vai subindo (padrao de chat), em vez de nascer no topo com um buraco embaixo. Com conteudo
       longo o margin auto colapsa pra 0 e o scroll segue igual — so muda o caso "pouca mensagem". */
    display: flex;
    flex-direction: column;
    overflow-y: scroll;
    /* GUARDA: no mobile NUNCA pode rolar na horizontal (todo o conteudo desloca). Qualquer elemento
       largo (chip de arquivo, token longo) fica clipado aqui; code-block tem seu proprio overflow-x
       interno (continua rolavel dentro da box). */
    overflow-x: hidden;
    overscroll-behavior-y: contain;
    scroll-behavior: auto;
    /* Anti-glitch de repaint do iOS (bloco PRETO no momentum scroll): fundo solido (area
       nao-pintada vira o bg, nao preto). Removido -webkit-overflow-scrolling:touch (legado) E o
       translateZ — o translateZ criava uma CAMADA que renderizava PRETA quando o iOS nao repintava
       a tempo (por isso o preto era puro, ignorando o bg). O guard no fit() (Chat) tira o thrash. */
    background: var(--surface-inset);
    /* A folga do dock NAO mora aqui — mora no .messages-inner. Ver o comentario la embaixo: padding
       de FUNDO num container de rolagem e o pedaco de CSS que os navegadores tratam diferente, e a
       conversa curta (que nem rola) e onde a diferenca aparece. */
    /* Navbar overlay (glass): a 1a msg limpa a navbar; ao rolar, o conteudo passa POR BAIXO dela. */
    padding-top: calc(var(--nav-h, 56px) + var(--space-3));
  }

  .messages-inner {
    /* O fundo carrega a altura REAL do dock (--dock-h, medido por ResizeObserver no Chat) + respiro,
       pra ultima mensagem sempre limpar o vidro do composer, mesmo com anexo/multilinha.
       Por que AQUI e nao no .message-list (que e quem rola): padding de fundo em container de
       rolagem e justamente o ponto onde WebKit e Blink discordam — o Blink soma no scrollHeight, o
       WebKit descarta. Com conversa LONGA a diferenca nao aparece (a rolagem esconde o problema);
       com conversa CURTA, que nem chega a rolar, o `margin-top: auto` gruda este bloco no fundo da
       caixa e, sem a folga valendo, a ultima mensagem nasce ATRAS do composer — so aparecia depois
       que a conversa crescia o bastante pra rolar. Reproduzido no iPhone em 09/08/2026 (no Chrome
       do desktop a mesma tela media certo, por isso demorou a cair a ficha).
       Num elemento em fluxo normal, padding e padding nos dois motores.
       --cp-tts-h: barra/pill de TTS (montada no App.svelte, FORA desta arvore) empilha por cima do
       dock. As pilulas flutuantes do Chat ja somavam isso; a lista nao, e a cauda sumia atras dela. */
    padding: var(--space-4) var(--space-4)
             calc(var(--dock-h, 150px) + var(--cp-tts-h, 0px) + var(--space-3));
    display: flex;
    flex-direction: column;
    max-width: 600px;
    width: 100%;
    min-width: 0;       /* permite os filhos encolherem em vez de empurrar a largura */
    /* auto em cima (a ancora, ver .message-list), auto nas laterais (centraliza a coluna), 0 embaixo. */
    margin: auto auto 0;
  }

  /* Desktop: coluna de leitura fixa (~920px), como Claude/ChatGPT/Gemini (~740-920). Linha curta
     cansa menos que encher a viewport. Codigo/tabela longos rolam na horizontal dentro do proprio
     bloco (pre/.md-table tem overflow-x:auto), entao o cap nao os espreme. min(,94vw) da margem
     lateral em telas menores. */
  @media (min-width: 820px) {
    /* A largura vive numa variável porque quem manda nela é de fora: os degraus por tamanho de tela
       (abaixo), o teto maior quando o painel de contexto está aberto (Chat.svelte) e a escolha do
       usuário em Aparência → Largura. Sem a variável, cada um desses seria uma briga de
       especificidade entre arquivos. */
    /* A escala da largura (Aparencia -> Texto da conversa) entra AQUI, no teto, e nao no 94vw: o
       94vw e margem lateral minima da tela, nao preferencia de leitura. */
    /* A escala multiplica o que a coluna TERIA (o menor entre o teto de leitura e o espaco real), e
       nao o teto sozinho. Com o teto cru, numa janela onde o espaco ja e menor que ele — desktop de
       1440 com sidebar e painel de contexto da 891px — a coluna ja estava no limite e QUALQUER valor
       acima de 100 nao fazia nada: medido, 100 e 150 davam os mesmos 891px, metade do slider era
       decorativa. Com a base proporcional, reduzir sempre reduz; aumentar cresce ate onde houver
       espaco (o `min(..., 100%)` de fora e o limite fisico). */
    .messages-inner { --read-w: calc(min(920px, 100%) * var(--cp-width-scale, 1)); max-width: min(var(--read-w), 94vw); }
    /* Respiro lateral do TEXTO, não da coluna. Quando a coluna bate no teto e sobra tela, a margem
       vem do `margin: 0 auto`; mas com o painel de contexto aberto o teto sobe pra 1200px
       (Chat.svelte:1289) e a coluna passa a ocupar 100% do espaço — aí os 16px de padding eram tudo
       o que separava a primeira letra do trilho. Medido em 1514px de janela: sobravam ~25px. */
    .messages-inner { padding-inline: var(--space-6); }
  }
  @media (min-width: 1280px) {
    .messages-inner { padding-inline: var(--space-8); }
  }
  /* Tela grande tem espaço sobrando: a coluna cresce em degraus em vez de ficar presa nos 920 e
     deixar duas faixas vazias. Não vira largura livre de propósito — linha muito longa faz o olho
     perder a volta —, mas 1080/1200 ainda é confortável no tamanho de fonte daqui. */
  /* Os degraus são tokens porque a paleta Neutro os zera (app.css): lá a coluna para nos 920px em
     qualquer tela, como no MonoCode (896px fixos). O slider de largura continua por cima dos dois. */
  @media (min-width: 1600px) { .messages-inner { max-width: min(calc(min(var(--read-1600, 1080px), 100%) * var(--cp-width-scale, 1)), 82vw); } }
  @media (min-width: 1900px) { .messages-inner { max-width: min(calc(min(var(--read-1900, 1200px), 100%) * var(--cp-width-scale, 1)), 76vw); } }

  /* Leitura SÓLIDA (Aparência → Leitura; `auto` liga sozinho quando o fundo é uma imagem): a coluna
     da conversa vira uma folha quase opaca e a foto passa a viver no cromo e nas margens, em vez de
     ficar atrás do texto. Sem isto, quanto mais legível o texto, menos sobra da imagem — é o que o
     mock .claude/mock-fundo-imagem-completo.html compara lado a lado. */
  /* TEXTO: sem superfície nenhuma — a foto continua aparecendo entre as mensagens, e o que muda é
     o texto: contraste cheio e uma sombra curta que o segura mesmo sobre as partes claras da
     imagem. É o padrão do 'auto' porque a conversa é a página, e um retângulo do tamanho da tela
     lê como outro site colado por cima. */
  :global(html[data-read='text']) .messages-inner {
    /* Os tokens de texto do app são de propósito MAIS ESCUROS que branco (app.css:24 — branco puro
       sobre fundo escuro sangra nas bordas e cansa em sessão longa). Sobre uma FOTO a conta muda:
       ali o fundo é claro em pedaços e o texto precisa voltar pro branco. `--cp-text-boost` (0..100,
       slider "Contraste") diz quanto dessa volta acontece — 0 mantém o conforto, 100 é branco puro.
       Redefinir o token aqui alcança os filhos que usam var(--text-primary) por conta própria; só
       trocar `color` pegava apenas o texto que herda. */
    --text-primary: color-mix(in srgb, #fff calc(var(--cp-text-boost, 60) * 1%), var(--text-primary-base));
    --text-secondary: color-mix(in srgb, #fff calc(var(--cp-text-boost, 60) * 0.7%), var(--text-secondary-base));
    /* muted é onde estão as linhas de ferramenta e os horários — o texto mais fraco da tela, e o
       primeiro a sumir sobre a parte clara da foto. Sobe junto, num passo menor. */
    --text-muted: color-mix(in srgb, #fff calc(var(--cp-text-boost, 60) * 0.55%), var(--text-muted-base));
    color: var(--text-primary);
    text-shadow: 0 1px 3px rgba(0, 0, 0, calc(var(--cp-read-alpha, 92) * 0.009)),
                 0 0 12px rgba(0, 0, 0, calc(var(--cp-read-alpha, 92) * 0.006));
  }
  /* No tema CLARO o reforço vai pro outro lado. A regra acima empurra o texto pro BRANCO e põe
     sombra preta: certo sobre foto num app escuro, suicida num app claro, onde --text-primary-base
     já é #221d1b (app.css:104). Misturar 60% de branco nele dá cinza claro, e sobre a parte clara da
     foto a conversa some — foi o que apareceu no print. Aqui o alvo é o PRETO e o halo é branco,
     mesma conta e mesmo slider, espelhados. */
  :global(html[data-theme='light'][data-read='text']) .messages-inner {
    --text-primary: color-mix(in srgb, #000 calc(var(--cp-text-boost, 60) * 1%), var(--text-primary-base));
    --text-secondary: color-mix(in srgb, #000 calc(var(--cp-text-boost, 60) * 0.7%), var(--text-secondary-base));
    --text-muted: color-mix(in srgb, #000 calc(var(--cp-text-boost, 60) * 0.55%), var(--text-muted-base));
    text-shadow: 0 1px 3px rgba(255, 255, 255, calc(var(--cp-read-alpha, 92) * 0.009)),
                 0 0 12px rgba(255, 255, 255, calc(var(--cp-read-alpha, 92) * 0.006));
  }

  /* FOLHA: o oposto — card explícito atrás da conversa inteira, com moldura e sombra.
     --cp-read-alpha (0..100) vem do slider: 100 tapa a foto, 0 some com a folha. */
  :global(html[data-read='solid']) .messages-inner {
    background: color-mix(in srgb, var(--bg-elevated) calc(var(--cp-read-alpha, 92) * 1%), transparent);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    padding: var(--space-4);
    /* margin-BOTTOM so: margin-block aqui (especificidade maior que a regra base) sobrescrevia o
       margin-top:auto da ancora e a conversa curta voltava a nascer no topo so neste modo.
       O `padding` acima ZERA a folga do dock da regra base — e sem repor, so neste modo a ultima
       mensagem voltava pra tras do composer. Repoe como MARGEM (e nao padding) de proposito: aqui a
       folga esta FORA do cartao, senao a folha ganhava um vazio de ~180px desenhado no fim dela. */
    margin-bottom: calc(var(--dock-h, 150px) + var(--cp-tts-h, 0px) + var(--space-3));
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.28);
  }

  /* Bubble enfileirado: ainda nao processado pelo Claude — atenuado ate solidificar. Precisa ser
     flex-column pra que UserBubble/ImageBubble (que alinham pelo pai flex) fiquem na mesma margem
     esquerda da resposta — senao o wrapper block muda o comportamento do align-self da imagem. */
  .agentes-rodando { margin-top: var(--space-2); }
  .pending-bubble {
    display: flex;
    flex-direction: column;
    /* align-items default (stretch): o UserBubble (.bubble-wrap) ocupa a largura e alinha o balao
       sozinho; a ImageBubble usa align-self. NAO trocar por flex-start/flex-end aqui: encolheria o
       bubble-wrap pro min-content -> palavra curta ("sim") quebrava letra a letra. */
    opacity: 0.5;
    transform: scale(0.97);
    transition: opacity 360ms var(--spring), transform 360ms var(--spring);
  }
  /* Solidificado: o Claude ja consumiu a fila -> vira bubble normal (sem atenuar). */
  .pending-bubble.solid {
    opacity: 1;
    transform: none;
  }

  /* Msg da fila durável (evento sintetico "queued-"): mesma margem das demais, atenuada enquanto
     esta na fila. Acende sozinha quando o Claude fica idle (transition). */
  .notice {
    margin: var(--space-2) 0;
    text-align: center;
    font-size: 0.78rem;
    color: var(--text-muted);
  }
  .notice-hook p { margin: 0; }
  .notice-hook .notice-hook-texto {
    max-width: 60ch;
    margin-inline: auto;
    opacity: 0.8;
    text-wrap: balance;
  }
  .queued-row {
    display: flex;
    flex-direction: column;
    /* stretch (default): bubble de texto ocupa a largura e alinha sozinho; imagem usa align-self.
       flex-start/flex-end encolhem o bubble pro min-content -> "sim" quebrava letra a letra. */
    transition: opacity 240ms var(--ease-out), transform 360ms var(--spring);
  }
  .queued-row.dim {
    opacity: 0.5;
    transform: scale(0.97);   /* na fila: atenua E encolhe um tico; assenta com spring ao ser aceita. */
  }
  /* Entrega perdida: o texto explica o que fazer ("reenvie"), porque a bolha sozinha nao distingue
     "esperando a vez" de "nao chegou". Comeca na MESMA margem esquerda da bolha que ele anota —
     neste app a bolha do usuario nao vai pro lado direito da tela (UserBubble .bubble-wrap:
     align-items: flex-start), entao um `align-self: flex-end` jogaria o aviso pra borda oposta,
     longe da mensagem. Sem `align-self` de proposito: o stretch do .queued-row e o que mantem o
     bubble-wrap na largura toda (ver .pending-bubble). */
  .queued-perdida {
    margin: 2px 0 0 var(--space-1);
    font-size: var(--text-xs);
    color: var(--error);
    display: flex; align-items: center; gap: var(--space-2);
  }
  .queued-perdida p { margin: 0; }
  /* `relative`: bloco com overflow proprio (ver docs/decisoes/frontend.md, regra do .sr-only). */
  .hook-erro {
    position: relative;
    margin: 2px 0 0 var(--space-1);
    font-size: var(--text-xs);
    color: var(--text-secondary);
  }
  .hook-erro p { margin: 0; color: var(--error); }
  .hook-erro pre {
    margin: 2px 0 0; max-height: 8em; overflow: auto;
    white-space: pre-wrap; overflow-wrap: anywhere;
    font-family: var(--font-mono);
  }
  .queued-descartar {
    min-height: 0; padding: 2px 8px; border-radius: var(--radius-sm);
    font-size: var(--text-xs); color: var(--text-secondary);
    background: var(--surface-raised); border: 1px solid var(--border-subtle);
  }

  /* Botao flutuante "ir pro fim": fixo no canto, acima do dock (bottom = altura do composer + respiro).
     z acima das msgs, abaixo dos sheets. So aparece quando scrolledUp (rolou +1 tela pra cima). */
  .to-bottom {
    position: fixed;
    right: var(--space-4);
    z-index: 6;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--surface-raised);
    border: 1px solid var(--border-default);
    color: var(--text-primary);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35);
    cursor: pointer;
    -webkit-tap-highlight-color: transparent;
    transition: transform 140ms var(--ease-out), background 140ms var(--ease-out);
  }
  .to-bottom:active {
    transform: scale(0.92);
    background: var(--bg-hover);
  }

  /* Com mensagem nova escondida, o botao deixa de ser "voltar pro fim" e passa a ser AVISO: sem
     isso ele e um chevron cinza igual ao de sempre, e a pessoa nao tem como saber que a conversa
     andou sem ela. */
  .to-bottom.tem-novas {
    border-color: var(--accent);
    color: var(--accent);
  }
  .to-bottom.tem-novas::after {
    content: '';
    position: absolute;
    top: -2px;
    right: -2px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--accent);
    border: 2px solid var(--bg-base);
  }
</style>
