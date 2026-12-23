<script lang="ts">
  import { linkedText } from './OptionButtons.svelte';
  import { onMount, onDestroy, untrack } from 'svelte';
import * as m from '../paraglide/messages';
import { textoProblema } from '../lib/problema';
import GroupGlyph from './icons/GroupGlyph.svelte';
  import AssistantBubble from './AssistantBubble.svelte';
  import ProviderGlyph from './icons/ProviderGlyph.svelte';
  import {
    getHistoryTailCached, getHistoryTailForServer, sendInputForServer, selectOptionForServer,
    uploadFileForServer, transcribeFileForServer,
  } from '@hangar/core';
  import { ditadoEstilo } from '../lib/ditadoEstilo.svelte';
  import { relativeTime, bubblesFromTail, contextRefsPlainText, pairColor, parsePeerMessage, parseRealtimeDelegation, providerTag, isOrq, shownState, withoutSubagentTag } from '@hangar/core';
  import { parseStatusLine } from '@hangar/core';
  import { lerSubagenteCodex, rotuloSubagente } from '../lib/subagenteCodex';
  import { loopBadge, LOOP_TONE_COLOR, type ChatEvent } from '@hangar/core';
  import { planBadge } from '@hangar/core';
  import PlanBar from './PlanBar.svelte';
  import StateChip from './StateChip.svelte';
  import type { Server } from '../lib/auth';
  import { money2 } from '../lib/fmt';
  import { moeda } from '../lib/moeda.svelte';
  import type { BoardRow, PendingMsg } from '../screens/Board.svelte';

  interface Props {
    session: BoardRow;
    server: Server;
    color: string;                    // cor do servidor (dot)
    // Estado IÇADO no Board. O quadro tem um {#each} POR COLUNA, então quando a sessão muda de estado
    // a row sai de um bloco e entra em outro — o Svelte DESTRÓI e recria este componente. Nada que
    // precise sobreviver ao envio (que é justamente o que muda o estado) pode morar aqui dentro.
    draft: string;
    onDraftChange: (t: string) => void;
    pending: PendingMsg[];
    // Updater (prev => next), não setter: o card pode ser destruído NO MEIO do próprio envio e o
    // callback segue apontando pro Map do Board. Reler a prop `pending` depois do await leria a de
    // uma instância morta; a função recebe sempre o valor atual da fonte da verdade.
    updatePending: (fn: (prev: PendingMsg[]) => PendingMsg[]) => void;
    sendError: string;
    onSendError: (m: string) => void;
    onOpen: () => void;               // abre o chat completo
    // Canvas: o card preenche o wrapper (a altura vem de fora). Board não passa → comportamento intacto.
    fill?: boolean;
    // Canvas: clicar no chip 🤝 reúne o grupo em volta deste card. Board não passa → chip estático.
    onGatherPair?: (() => void) | null;
    // Canvas: botão de sair do grupo — lá não existe área neutra pra soltar e pedir saída (a
    // Sidebar/Board usam o fundo da lista/coluna). Opcional: sem prop, o botão não aparece.
    onLeavePair?: (() => void) | null;
    // Linha do orquestrador sem LLM: o rodapé troca o campo por um botão que abre o árbitro.
    onOpenArbiter?: ((name: string) => void) | null;
  }
  let {
    session, server, color, draft, onDraftChange,
    pending, updatePending, sendError, onSendError, onOpen, fill = false, onGatherPair = null,
    onLeavePair = null, onOpenArbiter = null,
  }: Props = $props();

  const TAIL = 15;
  let events = $state<ChatEvent[]>([]);
  let tailError = $state('');
  let loading = $state(true);
  let bodyEl = $state<HTMLElement>();
  // Semeia UMA vez com o rascunho içado; daqui pra frente o dono do texto é o card (untrack: reagir a
  // `draft` faria o Board reescrever por cima do que está sendo digitado).
  let text = $state(untrack(() => draft));
  // Rascunho içado: cada tecla persiste no Map do Board. Corpo em BLOCO de propósito — o
  // onDraftChange do Board é `(t) => drafts.set(...)`, que DEVOLVE o Map; num arrow de corpo-expressão
  // o Svelte leria esse retorno como teardown do efeito e quebraria (effect_returns_value).
  $effect(() => {
    onDraftChange(text);
  });

  // `seq` invalida o resultado de um fetch cuja instância já foi descartada (troca de coluna): sem
  // isto uma cauda de 8s resolve em estado morto e ainda ocupa uma das ~6 conexões/host — competindo
  // com a espiada do hover da Sidebar, que usa o MESMO endpoint.
  let seq = 0;
  async function loadTail() {
    const my = ++seq;
    // Retry re-arma o estado de base: `loading` volta a bloquear o loadMore concorrente (sem isto
    // as duas fetches dividiam o mesmo seq e a última a responder vencia calada) e a paginação é
    // descartada de propósito (tailLimit/atEnd casam com os events de base que vão entrar).
    loading = true;
    tailLimit = TAIL;
    atEnd = false;
    try {
      // Cache por serverId::name::state::last_activity (api.ts): reentrar na view não refaz as
      // dezenas de GET; flip de coluna OU atividade nova mudam a chave -> fetch fresco. `at` =
      // instante em que a cauda foi REALMENTE buscada (não o do hit): só ecos confirmados antes
      // disso podem se aposentar.
      const { evs, at } = await getHistoryTailCached(
        server, session.name, TAIL, session.state, session.last_activity,
      );
      if (my !== seq) return;
      events = evs;
      tailError = '';
      // Veio menos que o pedido = a conversa INTEIRA já está aqui — sem isto o botão "mensagens
      // anteriores" aparecia em toda sessão de >=15 eventos e o clique só descobria o fim à toa.
      atEnd = evs.length < TAIL;
      retirePending(at);
      requestAnimationFrame(() => bodyEl?.scrollTo({ top: bodyEl.scrollHeight }));
    } catch {
      if (my !== seq) return;
      // Falha por-requisição (timeout de 8s / 404 / 500) com o SSE do Board saudável NÃO acende o
      // banner de offline (que é por servidor inteiro): sem marcador o card ficava em branco, igual a
      // sessão vazia, e sem retry — a cauda só roda no mount.
      tailError = m.board_falha_carregar();
    } finally {
      if (my === seq) loading = false;
    }
    // Cauda válida mas quase sem bolha (<2 — turno longo de tool_use/tool_result espreme o texto
    // pra fora da janela): amplia UMA vez (+PAGE cobre a quase totalidade das cadeias reais).
    // Se ainda ficar curto, o botão "mensagens anteriores" e o wheel-pra-cima continuam de lá.
    if (my === seq && !tailError && events.length > 0 && bubblesFromTail(events).length < 2) {
      loadMore();
    }
  }
  onMount(loadTail);

  // "Quase-live" sem SSE por card (invariante ~6 conexões/host): no canvas o card NUNCA remonta
  // (não há colunas), então o corpo congelava no fetch do mount mesmo com o chip de estado
  // atualizando pelo stream da lista. Aqui: estado/atividade novos na prop -> refaz a cauda (o
  // cache por chave torna "nada mudou de verdade" um hit sem rede). Se o usuário está LENDO
  // histórico (scroll fora do fim), adia — refaz quando ele voltar pro fim (onBodyScroll).
  let liveSeen = '';
  // $state: vira o chip "▼ novas mensagens" no template — adiar em silêncio fazia parecer que o
  // card só recebia depois de rolar.
  let refreshPending = $state(false);
  function nearBottom(): boolean {
    return !bodyEl || bodyEl.scrollTop >= bodyEl.scrollHeight - bodyEl.clientHeight - 120;
  }
  $effect(() => {
    const sig = `${session.state}::${session.last_activity ?? 0}`;
    if (liveSeen === sig) return;
    const first = liveSeen === '';
    liveSeen = sig;
    if (first) return;              // mount já carrega via onMount
    if (nearBottom()) loadTail();
    else refreshPending = true;
  });

  // Paginação pra trás: rolar até o TOPO do corpo busca uma janela maior (a conversa inteira em
  // páginas de PAGE, não só a cauda de 15). Direto no getHistoryTailForServer (sem cache): o limit
  // varia e o backend faz tail-read barato. Âncora de leitura preservada via delta de scrollHeight.
  const PAGE = 50;
  let tailLimit = TAIL;
  // $state: o template esconde o botão "mensagens anteriores" quando a conversa inteira já veio.
  let atEnd = $state(false);
  let loadingMore = $state(false);
  let lastMoreAt = 0;
  async function loadMore() {
    if (loadingMore || loading || atEnd || !bodyEl) return;
    // Throttle: wheel dispara por notch/frame — sem isto, backend fora + gesto contínuo de
    // scroll-up virava rajada de fetches falhando em sequência.
    if (Date.now() - lastMoreAt < 400) return;
    lastMoreAt = Date.now();
    loadingMore = true;
    const my = seq;
    const prevH = bodyEl.scrollHeight;
    const want = tailLimit + PAGE;
    const startedAt = Date.now();
    try {
      const evs = await getHistoryTailForServer(server, session.name, want);
      if (my !== seq) return;
      if (evs.length < want) atEnd = true;
      tailLimit = want;
      events = evs;
      tailError = '';
      // Mesmo contrato do loadTail: a janela nova contém ecos que o backend já confirmou antes do
      // fetch — sem aposentá-los, a msg aparecia 2x (bolha real + eco pendente) até o remount.
      retirePending(startedAt);
      requestAnimationFrame(() => {
        if (bodyEl) bodyEl.scrollTop = bodyEl.scrollHeight - prevH;
      });
    } catch {
      // Sinaliza no mesmo canal do tail inicial (retry recarrega a base) — nunca falha calada.
      if (my === seq) tailError = m.board_falha_carregar_mais();
    } finally {
      // Incondicional: é o flag DESTA chamada, não do resultado compartilhado — condicionar ao seq
      // deixava "carregando mais…" preso pra sempre quando um retry invalidava o fetch em voo.
      loadingMore = false;
    }
  }
  function onBodyScroll() {
    if (bodyEl && bodyEl.scrollTop <= 0 && !loading) loadMore();
    // Atualização adiada enquanto lia histórico: voltou pro fim -> aplica.
    if (refreshPending && nearBottom() && !loading) {
      refreshPending = false;
      loadTail();
    }
  }
  // Wheel-pra-cima pagina MESMO sem overflow: conteúdo curto não gera evento de scroll nunca
  // (beco sem saída — "sei que tem mais msg e não consigo rolar"). No topo (ou sem barra), girar
  // pra cima busca a página anterior.
  function onBodyWheel(e: WheelEvent) {
    // Com erro pendente, o wheel NÃO re-tenta (senão spam contra backend instável) — a retomada é
    // pelo botão de retry explícito.
    if (e.deltaY < 0 && bodyEl && bodyEl.scrollTop <= 0 && !loading && !tailError) loadMore();
  }

  // Retira o eco que o backend JÁ tinha confirmado quando esta cauda começou: /input 200 = texto na
  // fila durável (ou já digitado no transcript), e o merged_history devolve os dois deduplicados no
  // BACKEND (ts-aware, pqueue.py:327) — daí em diante a bolha real cobre o eco. Compara TEMPO, nunca
  // texto: casar por texto só conseguia falso-positivo (um "ok" antigo na cauda engolia o "ok"
  // recém-digitado -> msg some sem rastro -> você redigita -> entrega dobrada).
  // ackAt = 0 -> POST ainda em voo: segue pendente (a cauda não teria como conter).
  function retirePending(startedAt: number) {
    updatePending((prev) => prev.filter((p) => !p.ackAt || p.ackAt > startedAt));
  }

  // ── Composer completo (anexos + ditado): mini do Composer do chat, MESMO formato de mensagem
  // ("legenda — 📎 imagem: <path>", uma linha; transcrição vira texto + "📎 audio: <path>") pra
  // toda a esteira de dedup/confirmação do backend funcionar igual. ──
  let fileInput = $state<HTMLInputElement>();
  let attach = $state<File[]>([]);
  let attachBusy = $state(false);
  let recState = $state<'idle' | 'starting' | 'rec' | 'busy'>('idle');
  let recorder: MediaRecorder | null = null;
  let recStream: MediaStream | null = null;
  let recChunks: Blob[] = [];
  let recGeneration = 0;
  let destroyed = false;

  function releaseMicrophone() {
    recStream?.getTracks().forEach((track) => track.stop());
    recStream = null;
    recorder = null;
  }

  // Card destruído GRAVANDO (troca de coluna/estado remonta o card — ver comentário do topo): sem
  // teardown o mic ficava ligado pra sempre numa closure morta, indicador aceso. Mesmo papel do
  // teardownRecording+onDestroy do Composer do chat.
  onDestroy(() => {
    destroyed = true;
    if (recorder?.state === 'recording') recorder.stop();
    releaseMicrophone();
  });

  function onFiles(e: Event) {
    const files = [...((e.target as HTMLInputElement).files ?? [])];
    if (files.length) attach = [...attach, ...files];
    if (fileInput) fileInput.value = '';
  }
  function dropAttach(i: number) {
    attach = attach.filter((_, k) => k !== i);
  }

  async function toggleRec() {
    if (recState === 'rec') { recorder?.stop(); return; }
    if (recState === 'starting') { recGeneration++; recState = 'idle'; return; }
    if (recState !== 'idle') return;
    recState = 'starting';
    const generation = ++recGeneration;
    let stream: MediaStream | null = null;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (destroyed || generation !== recGeneration) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      recStream = stream;
      recChunks = [];
      const activeRecorder = new MediaRecorder(stream);
      recorder = activeRecorder;
      activeRecorder.ondataavailable = (e) => { if (recorder === activeRecorder && e.data.size) recChunks.push(e.data); };
      activeRecorder.onstop = async () => {
        if (destroyed || recorder !== activeRecorder) return;
        releaseMicrophone();
        recState = 'busy';
        try {
          const blob = new Blob(recChunks, { type: activeRecorder.mimeType || 'audio/webm' });
          // `limpar: true` porque isto é o MICROFONE, não um anexo — mesma regra do Composer. Sem
          // ele o card devolvia a transcrição crua ("cp send list", sem pontuação, com os "é... é")
          // enquanto o chat, com o mesmo áudio, devolvia limpa. Era o mesmo botão dando resultados
          // diferentes conforme a tela.
          const { path, text: tx, aviso } = await transcribeFileForServer(
            server, session.name, new File([blob], 'audio.webm', { type: blob.type || 'audio/webm' }),
            // Mesmo contrato do Composer: o estilo que a pill mostra vence a config do servidor.
            { limpar: true, estilo: ditadoEstilo.pronto ? ditadoEstilo.valor : undefined },
          );
          // Gravação sem fala (silêncio, ruído) volta com texto vazio e SEM aviso — a limpeza rodou
          // certo, só não havia o que limpar. Sem esta guarda o card montava um rascunho
          // " — 📎 audio: <path>" e não dizia nada: você falou, viu o mic parar, e não aconteceu
          // nada visível. O chat já barra isso (Composer.svelte:554); o card ficou pra trás pelo
          // mesmo motivo que ficou sem a limpeza.
          const t = tx.trim();
          if (!t) { onSendError(m.composer_transcricao_vazia()); return; }
          // A limpeza pode desistir e devolver o cru (provedor fora do ar, resposta rejeitada pelas
          // travas do narrar.py). O texto entra do mesmo jeito — perder o ditado seria pior —, mas o
          // motivo aparece: silenciar aqui é a falha calada que a regra do projeto proíbe.
          if (aviso) onSendError(aviso);
          // Igual ao chat: transcrição entra como texto editável + marcador do áudio original.
          const nt = (text ? text + ' ' : '') + t + ' — 📎 audio: ' + path;
          text = nt;
          // DIRETO no draft içado do Board (não só via $effect): se o card foi destruído durante o
          // await da transcrição (troca de coluna), o $effect já morreu e o texto sumia calado —
          // o draft sobrevive e o card remontado re-semeia dele.
          onDraftChange(nt);
        } catch (err) {
          onSendError(err instanceof Error ? err.message : m.board_falha_transcricao());
        } finally {
          recState = 'idle';
        }
      };
      activeRecorder.onerror = () => {
        if (destroyed || recorder !== activeRecorder) return;
        releaseMicrophone();
        recState = 'idle';
        onSendError(m.composer_falha_gravacao());
      };
      activeRecorder.start();
      recState = 'rec';
    } catch (err) {
      if (destroyed || generation !== recGeneration) return;
      // getUserMedia deu certo mas MediaRecorder/start falhou: solta o mic também neste caminho.
      stream?.getTracks().forEach((t) => t.stop());
      releaseMicrophone();
      recState = 'idle';
      onSendError(err instanceof Error ? err.message : m.board_microfone_indisponivel());
    }
  }

  async function send() {
    const raw = text.trim();
    if (!raw && attach.length === 0) return;
    onSendError('');
    let msg = raw;
    if (attach.length) {
      attachBusy = true;
      try {
        // Paths numa ÚNICA linha (backend rejeita '\n' no send-keys), imagem × arquivo pelo tipo.
        const parts: string[] = [];
        for (const f of attach) {
          const { path } = await uploadFileForServer(server, session.name, f);
          parts.push((f.type.startsWith('image/') ? `📎 ${m.board_imagem()}:` : `📎 ${m.board_arquivo()}:`) + path);
        }
        msg = (raw ? raw + ' — ' : '') + parts.join(' ');
      } catch (err) {
        // Upload falhou: mantém anexos + texto pro retry, nada se perde calado.
        onSendError(err instanceof Error ? err.message : m.board_falha_upload());
        attachBusy = false;
        return;
      }
      attachBusy = false;
    }
    const id = 'bp-' + Math.random().toString(36).slice(2, 10);
    updatePending((prev) => [...prev, { id, text: msg, ackAt: 0 }]);
    text = '';
    attach = [];
    try {
      await sendInputForServer(server, session.name, msg);
      // Aceito pelo backend: a partir daqui QUALQUER cauda nova já contém esta msg -> o eco pode sair.
      updatePending((prev) => prev.map((p) => (p.id === id ? { ...p, ackAt: Date.now() } : p)));
    } catch (err) {
      // 404 = sessão morta etc: remove o eco e SINALIZA — msg nunca some calada.
      updatePending((prev) => prev.filter((p) => p.id !== id));
      // Devolve pro input SÓ se ele ainda estiver vazio: o envio NÃO tem timeout (de propósito), então
      // a janela é ilimitada e o usuário pode ter digitado outra coisa — sobrescrever comeria o texto.
      // Devolve a MSG COMPLETA (com os 📎 path já uploadados), não só o raw: os anexos já subiram e
      // reenviar o texto com os paths reaproveita — restaurar só o texto órfãozava os uploads.
      if (!text) text = msg;
      onSendError(err instanceof Error ? err.message : m.board_falha_envio());
    }
  }
  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); }
  }

  let optBusy = $state.raw<{ interactionId: string | null | undefined } | null>(null);
  async function answer(i: number, displayed: { server: Server; name: string; interactionId: string | null | undefined }) {
    if (optBusy && optBusy.interactionId === displayed.interactionId) return;
    optBusy = displayed;
    onSendError('');
    // option é 1-BASED (api.ts:150 -> backend Field(ge=1) -> (option-1)×Down + Enter).
    try { await selectOptionForServer(displayed.server, displayed.name, i + 1, displayed.interactionId); }
    catch (err) {
      if (session.interaction_id === displayed.interactionId) onSendError(err instanceof Error ? err.message : 'falha');
    }
    finally { if (optBusy === displayed) optBusy = null; }
  }

  // Corte da cauda crua em bolhas (sem resposta órfã) — puro/testável em format.ts, junto do
  // latestAssistantEvent que a espiada do hover usa sobre a MESMA cauda.
  const visible = $derived(bubblesFromTail(events));

  // Máscara de fade do topo SÓ quando o corpo transborda: com conversa curta o fade comia o texto
  // (1ª linha quase invisível sem nada pra rolar). Medida via RO (resize do card no canvas) +
  // re-medida quando a lista de bolhas muda.
  let bodyOverflows = $state(false);
  function measureOverflow() {
    if (bodyEl) bodyOverflows = bodyEl.scrollHeight > bodyEl.clientHeight + 4;
  }
  $effect(() => {
    if (!bodyEl) return;
    const ro = new ResizeObserver(measureOverflow);
    ro.observe(bodyEl);
    measureOverflow();
    return () => ro.disconnect();
  });
  $effect(() => {
    // TUDO que muda a altura interna do corpo sem redimensionar a caixa (RO fica mudo com
    // max-height fixo): bolhas, ecos pendentes, "carregando mais…", erro, pergunta/opções, spinner.
    void visible; void pending; void loadingMore; void tailError;
    void session.question; void session.options; void session.state; void session.label;
    requestAnimationFrame(measureOverflow);
  });

  // Modelo/contexto no composer: parse da statusline cacheada da lista (~20s de atraso, ver
  // SessionInfo.status_line). Sem statusline (captura pendente/tema sem emojis) a linha some.
  const meta = $derived(parseStatusLine(session.status_line));

  const loopChip = $derived(loopBadge(session.loop_status, session.loop_iter, session.loop_max));
  const planChip = $derived(planBadge(session));
  // Provider do card — só as não-Claude ganham chip (ver providerTag em lib/format).
  // O orquestrador não roda agente: glifo de provider nele seria mentira.
  const provTag = $derived(isOrq(session) ? null : providerTag(session.provider));
  // Código -> texto, igual ao SessionCard: código desconhecido some em vez de virar id cru na tela.
  const problema = $derived(
    textoProblema(session.problema),
  );
</script>

<article class="bcard" class:attention={shownState(session) === 'awaiting_input'} class:fill>
  {#if session.state === 'working'}
    <!-- Progresso indeterminado: o sinal de "trabalhando" do card. NÃO pulsa (só o dot da coluna
         "Precisa de você" pulsa no board inteiro). -->
    <div class="bc-progress" aria-hidden="true"></div>
  {/if}
  <header class="bc-head" onclick={onOpen} onkeydown={(e) => e.key === 'Enter' && onOpen()} role="button" tabindex="0">
    <span class="bc-dot" style="background: {color}" aria-hidden="true"></span>
    <span class="bc-name">{session.name}</span>
    <!-- Servidor por NOME, não só pela cor do dot: com 5+ servidores a cor sozinha não identifica. -->
    <span class="bc-srv" style="color: {color}" title={server.label}>{server.label}</span>
    {#if session.owner}
      <span class="bc-srv" title={m.sessao_do_convidado({ n: session.owner })}>👤&nbsp;{session.owner}</span>
    {/if}
    <!-- Pill de estado SÓ no canvas (fill): lá não há colunas dizendo o estado; no board a coluna
         já diz e o pill viraria ruído repetido. O desenho (vocabulário --pill-* do design system)
         mora no StateChip; este card era o precedente dele.
         O estado 'dead' nunca chega aqui: a lista não o traz (classify() só devolve dead no SSE
         por-sessão do Chat; ver docs/decisoes/frontend.md). -->
    {#if fill}
      <StateChip state={session.state} />
    {/if}
    <!-- Problema desta sessão: no board e no canvas ela está numa COLUNA por estado, então uma
         sessão Codex trabalhando sem hook aprovado ficaria calada na coluna errada. O aviso vem
         junto do nome, onde o olho já está. -->
    {#if problema}
      <span class="bc-problema" title={problema} aria-label={problema}>⚠</span>
    {/if}
    <span class="bc-time">{relativeTime(session.last_activity)}</span>
    <span class="bc-open" title={m.board_abrir_chat()}>⤢</span>
  </header>
  <!-- Linha de contexto do card: branch/par + infos da statusline (custo, tempo de sessão) — a
       "parte de cima" das infos compartilhadas do turno. Só aparece quando há o que mostrar. -->
  {#if provTag || session.branch || session.pair_peers?.length || meta?.costUsd != null || meta?.sessionTime || loopChip || session.engine || planChip}
    <div class="bc-sub">
      {#if provTag}
        <!-- Identidade da sessão, não estado: primeiro chip, tinta neutra — o card já usa cor pro
             servidor, pro estado e pro grupo pareado. -->
        <span class="prov-chip" title={`${m.sessao_grupo()} ${provTag}`}><span class="sr-only">{m.sessao_grupo()}&nbsp;{provTag}</span><ProviderGlyph provider={session.provider} size={12} /></span>
      {/if}
      {#if session.branch}<span class="bc-branch">⎇ {session.branch}</span>{/if}
      {#if session.engine}
        <!-- Sem isto nada no card distingue uma sessão de motor de uma da conta Anthropic. NÃO
             mostramos custo aqui: o preço que o Claude Code calcula é tabela Anthropic e mentiria. -->
        <span class="engine-chip" title={m.sessao_motor({ n: session.engine })}>⚙ {session.engine}</span>
      {/if}
      {#if loopChip}
        <!-- Loop runner (Task 11): mesmo formato do bc-chip, cor por tone (LOOP_TONE_COLOR). -->
        <span
          class="bc-chip"
          style="color: {LOOP_TONE_COLOR[loopChip.tone]}; background: color-mix(in srgb, {LOOP_TONE_COLOR[loopChip.tone]} 16%, transparent);"
          title={m.sessao_loop_runner()}
        >{loopChip.label}</span>
      {/if}
      {#if planChip}
        <span class="bc-chip plan-chip" class:plan-chip--done={planChip.complete} title={planChip.title}>{planChip.label}</span>
      {/if}
      {#if session.pair_peers?.length}
        <!-- Mesma chave escopada por servidor que o canvas usa (gid cru colide entre máquinas) —
             chip e moldura do MESMO grupo têm que ter a MESMA cor. -->
        {@const pc = session.pair_gid ? pairColor(`${session.serverId}::${session.pair_gid}`) : 'var(--text-muted)'}
        <!-- Cor POR GRUPO (gid): todos os membros carregam o mesmo chip tingido — dá pra VER quem
             pertence a quem em qualquer view. No canvas o chip vira botão: reúne o grupo. -->
        {#if onGatherPair}
          <button class="bc-chip bc-chip-btn"
                  style="background: color-mix(in srgb, {pc} 16%, transparent); color: {pc};"
                  onclick={(e) => { e.stopPropagation(); onGatherPair?.(); }}
                  title={m.board_pareada_com_clicar({ n: session.pair_peers.join(', ') })}>
            <GroupGlyph size={12} /> {session.pair_peers.join(', ')}
          </button>
        {:else}
          <span class="bc-chip"
                style="background: color-mix(in srgb, {pc} 16%, transparent); color: {pc};"
                title={m.board_pareada_com({ n: session.pair_peers.join(', ') })}><GroupGlyph size={12} /> {session.pair_peers.join(', ')}</span>
        {/if}
        {#if onLeavePair}
          <button class="bc-leave" onclick={(e) => { e.stopPropagation(); onLeavePair?.(); }}
                  title={m.board_sair_grupo()} aria-label={m.board_sair_grupo()}>✕</button>
        {/if}
      {/if}
      {#if meta?.costUsd != null}<span title={m.board_custo_sessao()}>💵 {money2(meta.costUsd, moeda.cur, moeda.rate)}</span>{/if}
      {#if meta?.sessionTime}<span title={m.board_tempo_sessao()}>⏱ {meta.sessionTime}</span>{/if}
    </div>
  {/if}
  <PlanBar {session} />

  <div class="bc-body" class:masked={bodyOverflows} bind:this={bodyEl} onscroll={onBodyScroll} onwheel={onBodyWheel}>
    <!-- "carregando…" só quando NÃO há o que mostrar: o card remonta a cada troca de coluna e os ecos
         içados sobrevivem — cair no loading por cima deles reintroduziria o sumiço da msg. -->
    {#if loading && visible.length === 0 && pending.length === 0}
      <p class="bc-empty">{m.board_carregando()}</p>
    {:else}
      {#if loadingMore}<p class="bc-empty">{m.board_carregando_mais()}</p>{/if}
      <!-- Descoberta explícita da paginação quando há mais história e o corpo não rola sozinho. -->
      {#if !loadingMore && !loading && !atEnd && events.length >= TAIL}
        <button class="bc-more" onclick={loadMore}>· {m.board_mensagens_anteriores()} ·</button>
      {/if}
      {#if !loading && !loadingMore && visible.length === 0 && pending.length === 0 && !tailError && events.length > 0}
        <p class="bc-empty">{m.board_cauda_ferramentas()}</p>
      {/if}
      {#each visible as e (e.id)}
        {#if e.kind === 'assistant_msg'}
          <!-- Sem sessionName: o FileAttachment resolveria o path contra o servidor ATIVO, que pode
               não ser o dono desta sessão (mesma razão do Compare.svelte:137-141). -->
          <AssistantBubble text={e.text ?? ''} animate={false} />
        {:else}
          {@const peer = e.text ? parsePeerMessage(e.text) : null}
          {@const voice = e.text ? parseRealtimeDelegation(e.text) : null}
          {@const sub = e.text ? lerSubagenteCodex(e.text) : null}
          {#if sub}
            <!-- Notificação de subagente do Codex (mensagem de user no rollout): uma linha, senão
                 o card do quadro enche de JSON. O relatório inteiro está no chat. -->
            <p class="bc-user bc-sub">{rotuloSubagente(sub.status)}</p>
          {:else if voice}
            <div class="bc-user bc-peer">
              <span class="bc-peer-chip">{m.voice_message_origin()}</span>
              <p class="bc-peer-text">{@render linkedText(voice.input, true)}</p>
            </div>
          {:else if peer}
            <!-- Recado de par ([de: X]/[grupo: X]): mesma linguagem da bolha do chat cheio
                 (chip 📟/📣 + tinta accent), versão compacta — sem isto o card mostrava o
                 prefixo cru como se fosse msg tua. -->
            <div class="bc-user bc-peer" class:bc-peer-group={peer.scope === 'group'} class:bc-peer-external={peer.scope === 'external'}>
              <span class="bc-peer-chip">{peer.scope === 'group' ? m.board_peer_grupo({ n: peer.from }) : peer.scope === 'panel' ? m.board_peer_painel({ n: peer.from }) : peer.scope === 'external' ? m.board_peer_fora({ n: peer.from }) : m.board_peer_de({ n: peer.from })}</span>
              <!-- Em <p> próprio (padrão do UserBubble): {peer.text} solto como irmão do span
                   herdava o whitespace do template como espaço inicial (pre-wrap o exibe). -->
              <p class="bc-peer-text">{@render linkedText(withoutSubagentTag(peer.text))}</p>
            </div>
          {:else}
            <p class="bc-user">{@render linkedText(contextRefsPlainText(e.text ?? ''), true)}</p>
          {/if}
        {/if}
      {/each}
      <!-- Meio-apagado enquanto o POST está EM VOO; sólido assim que o backend aceita (ackAt). -->
      {#each pending as p (p.id)}
        <p class="bc-user" class:bc-pending={!p.ackAt}>{@render linkedText(contextRefsPlainText(p.text), true)}</p>
      {/each}
      {#if tailError}
        <div class="bc-recovery" role="alert">
          <span class="bc-recovery-icon" aria-hidden="true">!</span>
          <span class="bc-recovery-copy"><b>{m.chat_nao_carregou_historico()}</b><span>{tailError}</span></span>
          <button class="bc-recovery-action" onclick={loadTail}>{m.lista_tentar_novamente()}</button>
        </div>
      {/if}
      {#if session.state === 'working' && session.label}
        <p class="bc-typing">✳ {session.label}</p>
      {/if}
      {#if refreshPending}
        <!-- Chegou resposta enquanto lias histórico: aviso clicável em vez de puxar teu scroll. -->
        <button class="bc-new" onclick={() => { refreshPending = false; loadTail(); }}>
          ▼ {m.board_novas_mensagens()}
        </button>
      {/if}
      {#if session.state === 'awaiting_input' && session.question}
        <div class="bc-question">
          <p>{@render linkedText(session.question)}</p>
          {#if session.options?.length}
            {#each [{ server, name: session.name, interactionId: session.interaction_id }] as displayed (displayed.interactionId)}
              <div class="bc-options">
                {#each session.options as opt, i (i)}
                  <button class="bc-opt" disabled={!!optBusy && optBusy.interactionId === displayed.interactionId} onclick={() => answer(i, displayed)}>{@render linkedText(opt)}</button>
                {/each}
              </div>
            {/each}
          {/if}
        </div>
      {/if}
    {/if}
  </div>

  <!-- `tracked === false` = claude aberto sem --session-id: transcript não rastreável, não recebe
       input. (Sem checar `dead`: esta lista nunca traz esse estado — ver COLS no Board.) -->
  {#if isOrq(session)}
    <footer class="bc-foot">
      <button class="bc-arbiter" disabled={!session.orq_arbiter || !onOpenArbiter}
              onclick={() => { if (session.orq_arbiter) onOpenArbiter?.(session.orq_arbiter); }}>{m.orq_talk_to_arbiter()}</button>
    </footer>
  {:else if session.tracked !== false}
    <footer class="bc-foot">
      {#if meta?.model || meta?.ctxPct != null}
        <div class="bc-meta">
          {#if meta.model}<span title={m.board_modelo_sessao()}>🤖 {meta.model}{meta.effort ? ` · ${meta.effort}` : ''}</span>{/if}
          {#if meta.ctxPct != null}
            <span class:bc-ctx-warn={meta.ctxPct >= 80} title={m.board_uso_janela()}>
              💬 {Math.round(meta.ctxPct)}%
            </span>
          {/if}
        </div>
      {/if}
      {#if attach.length}
        <div class="bc-attach">
          {#each attach as f, i (i)}
            <button class="bc-att" onclick={() => dropAttach(i)} title={m.board_remover_anexo()}>
              {f.type.startsWith('image/') ? '🖼' : '📄'} {f.name} ✕
            </button>
          {/each}
        </div>
      {/if}
      <div class="bc-inrow">
        <input type="file" multiple hidden bind:this={fileInput} onchange={onFiles} />
        <button class="bc-tool" onclick={() => fileInput?.click()} disabled={attachBusy}
                title={m.board_anexar_imagem()} aria-label={m.board_anexar()}>📎</button>
        <button class="bc-tool" class:bc-rec={recState === 'rec'} onclick={toggleRec}
                disabled={recState === 'busy'}
                title={recState === 'rec' ? m.board_parar_transcrever() : recState === 'starting' ? m.composer_cancelar_prep_mic() : m.board_gravar_audio()}
                aria-label={recState === 'starting' ? m.composer_cancelar_prep_mic() : m.board_gravar_audio()}>{recState === 'busy' || recState === 'starting' ? '…' : '🎤'}</button>
        <textarea rows="1" placeholder={attachBusy ? m.board_enviando_anexos() : recState === 'busy' ? m.board_transcrevendo() : m.composer_mensagem()}
                  bind:value={text} onkeydown={onKey}></textarea>
        <button class="bc-send" onclick={send}
                disabled={(!text.trim() && attach.length === 0) || attachBusy} aria-label={m.lista_enviar()}>↑</button>
      </div>
    </footer>
  {/if}
  <!-- FORA do guard acima de propósito: o erro não pode depender da condição que o input depende.
       `tracked === false` esconde o input mas NÃO esconde o picker de opções (fica no corpo) — o
       erro do answer() ficava engolido ali dentro. E se a sessão sumir da lista o card inteiro
       evapora: aí o recibo é o do Board (orphanErrors). Clicar dispensa. -->
  {#if sendError}
    <div class="bc-recovery bc-recovery--send" role="alert">
      <span class="bc-recovery-icon" aria-hidden="true">!</span>
      <span class="bc-recovery-copy"><b>{m.board_msg_nao_entregue()}</b><span>{sendError}</span></span>
      <button class="bc-recovery-dismiss" onclick={() => onSendError('')} title={m.board_dispensar()} aria-label={m.board_dispensar()}>×</button>
    </div>
  {/if}
</article>

<style>
  /* Card = a superfície do board. Elevação por BORDA hairline, nunca sombra (não lê em dark).
     Sem fundo tingido por estado: a luminância é o eixo de hierarquia aqui. */
  .bcard {
    position: relative;
    display: flex; flex-direction: column;
    /* flex-shrink: 0 é OBRIGATÓRIO: no Board o item flex da .col-cards é o .board-card-wrap (o
       wrapper de arrasto), não o .bcard direto, mas o encolhimento zero tem que valer pro card
       também — no default (shrink: 1) o navegador espreme TODOS os cards pra caber na coluna, com
       ~13 sessões cada um cai pra ~54px, o header resiste e o .bc-body colapsa pra ~0: cards
       vazios, sem conversa nenhuma. A coluna já tem overflow-y: auto; é ela que deve rolar. */
    flex-shrink: 0;
    background: var(--surface-card);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    box-shadow: none;
    overflow: hidden;
    transition: border-color 140ms var(--ease-out);
  }
  .bcard:hover { border-color: var(--border-default); }
  /* Quem espera por você: borda INTEIRA tingida de warning (side-stripe é ban do design system;
     a listra lateral virou aro completo, mais legível de qualquer ângulo do canvas). */
  .bcard.attention { border-color: color-mix(in srgb, var(--warning) 45%, transparent); }
  .bcard.attention:hover { border-color: color-mix(in srgb, var(--warning) 65%, transparent); }
  /* Canvas: o wrapper dita a altura; o corpo vira o flexível (o teto de 240px é regra da COLUNA). */
  .bcard.fill { height: 100%; display: flex; flex-direction: column; }
  .bcard.fill .bc-body { max-height: none; flex: 1; }
  /* Respiro proporcional à largura do CARD (container query, não media: no canvas o card é
     redimensionado à mão e a janela não diz nada sobre ele). Na coluna do board fica em 16px;
     esticado no canvas, 16px de cada lado num card de 900px deixava o texto colado na borda. */
  .bcard.fill { container-type: inline-size; }
  @container (min-width: 520px) {
    .bc-head { padding: var(--space-3) var(--space-6) var(--space-2); }
    .bc-sub { padding: 0 var(--space-6) 10px; }
    .bc-body { padding: 2px var(--space-6) var(--space-5); }
    .bc-foot { padding: var(--space-3) var(--space-6); }
  }
  @container (min-width: 860px) {
    .bc-head { padding: var(--space-4) var(--space-8) var(--space-2); }
    .bc-sub { padding: 0 var(--space-8) var(--space-3); }
    .bc-body { padding: 2px var(--space-8) var(--space-6); gap: var(--space-3); }
    .bc-foot { padding: var(--space-3) var(--space-8); }
  }
  .bc-progress {
    position: absolute; top: 0; left: 0; right: 0; height: 2px; overflow: hidden;
    background: transparent;
  }
  .bc-progress::after {
    content: ''; position: absolute; inset: 0; width: 40%;
    background: var(--accent);
    animation: bc-slide 1.6s var(--ease-in-out) infinite;
  }
  @keyframes bc-slide { from { transform: translateX(-100%); } to { transform: translateX(350%); } }
  .bc-head {
    display: flex; align-items: center; gap: 8px; min-width: 0;
    padding: 10px var(--space-4) 6px; cursor: pointer;
  }
  /* Linha 2 do header: branch/par/custo/tempo — tira o ruído da linha do nome. */
  .bc-sub {
    display: flex; flex-wrap: wrap; gap: 10px; align-items: center;
    padding: 0 var(--space-4) 8px;
    font-size: var(--text-xs); color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }
  .bc-head:hover { background: var(--bg-hover); }
  .bc-dot { width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0; }
  /* Peso 510, não 600: hierarquia por luminância. 14px: é o título do card. */
  .bc-name { font-size: 14px; font-weight: 510; color: var(--text-primary); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .bc-branch, .bc-chip, .bc-time { font-size: var(--text-xs); color: var(--text-muted); flex-shrink: 0; }
  /* Nome do servidor como PILL tingida na cor do dot — identifica com 5+ servidores sem gritar.
     Encolhe com ellipsis antes do nome da sessão. */
  .bc-srv {
    font-size: var(--text-xs); font-weight: 600; flex-shrink: 1; min-width: 0; max-width: 9em;
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
    background: color-mix(in srgb, currentColor 12%, transparent);
    padding: 1px 8px; border-radius: var(--radius-full);
  }
  /* Chip do par carrega NOMES: teto + ellipsis pra não engolir o header (tooltip tem a lista).
     Tinta/cor vêm inline (pairColor por gid). */
  .bc-chip {
    max-width: 11em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
    padding: 1px 8px; border-radius: var(--radius-full);
  }
  /* Progresso do plano (Task 3): só as cores — o resto vem do .bc-chip. */
  .plan-chip { background: var(--accent-dim); color: var(--accent); }
  .plan-chip--done { background: color-mix(in srgb, var(--success) 14%, transparent); color: var(--success); }
  /* Provider da sessão (Codex/Pi): rótulo neutro, mesma caixa do engine-chip sem a tinta accent. */
  /* Só o glifo, como na Sidebar e no SessionCard: cada agente tem marca própria, e o nome escrito
     ao lado repetia o desenho. O nome fica no title e no leitor de tela. */
  .prov-chip {
    display: inline-flex; align-items: center;
    color: var(--text-muted); background: var(--surface-raised);
    border: 1px solid var(--border-subtle);
    padding: 1px 3px; border-radius: var(--radius-full);
    flex-shrink: 0;
  }
  /* Motor de modelo (Task 5): sessao rodando fora da conta Anthropic. */
  .engine-chip {
    font-size: 10px; font-weight: 700; letter-spacing: 0.02em;
    color: var(--accent); background: var(--accent-dim);
    padding: 1px 6px; border-radius: var(--radius-full);
    flex-shrink: 0;
  }
  .bc-chip-btn {
    border: 0; font: inherit; font-size: var(--text-xs); cursor: pointer;
    min-height: 0; min-width: 0; line-height: inherit;
  }
  .bc-chip-btn:hover { filter: brightness(1.2); }
  /* Sair do grupo: ícone mudo ao lado do chip, só ganha cor de aviso no hover — não compete com o
     chip (que carrega os nomes) nem com o resto da linha. */
  .bc-leave {
    display: inline-flex; align-items: center; justify-content: center; flex-shrink: 0;
    width: 18px; height: 18px; padding: 0; min-height: 0; min-width: 0;
    border: 0; border-radius: 50%; background: none; cursor: pointer;
    color: var(--text-muted); font-size: 11px; line-height: 1;
  }
  .bc-leave:hover { background: color-mix(in srgb, var(--error) 16%, transparent); color: var(--error); }
  .bc-problema { color: var(--warning); flex-shrink: 0; cursor: help; }
  .bc-time { margin-left: auto; }
  .bc-open { color: var(--text-muted); flex-shrink: 0; }
  /* Fade SÓ no topo (o rodapé é a msg mais recente — o que você não quer apagar). Dois masks:
     o segundo preserva a scrollbar, senão ela some junto com o conteúdo mascarado. */
  .bc-body {
    max-height: 240px; overflow-y: auto;
    /* contain: com o mouse sobre o card, o wheel para na borda do card — sem encadear pro scroll
       da coluna/canvas (que fazia a lista subir e o card fugir de baixo do cursor). */
    overscroll-behavior: contain;
    padding: 2px var(--space-4) var(--space-4);
    display: flex; flex-direction: column; gap: 10px;
  }
  /* Aviso de atualização adiada: sticky no pé do scroll, não puxa o teu ponto de leitura. */
  .bc-new {
    position: sticky; bottom: 0; align-self: center;
    background: var(--accent-dim); color: var(--accent);
    border: 0; border-radius: var(--radius-full);
    font-family: inherit; font-size: var(--text-xs); font-weight: 600;
    padding: 3px 12px; cursor: pointer; min-height: 0; min-width: 0;
  }
  /* Fade SÓ com transbordo real (class:masked): em conversa curta a máscara comia a 1ª linha sem
     haver nada pra rolar. Dois masks: o segundo preserva a scrollbar. */
  .bc-body.masked {
    --mask-h: 28px; --sb-w: 8px;
    mask-image:
      linear-gradient(to bottom, transparent, black var(--mask-h)),
      linear-gradient(black, black);
    mask-size: calc(100% - var(--sb-w)) 100%, var(--sb-w) 100%;
    mask-position: 0 0, 100% 0;
    mask-repeat: no-repeat, no-repeat;
  }
  .bc-empty { color: var(--text-muted); font-size: var(--text-xs); }
  .bc-more {
    align-self: center; background: none; border: 0; cursor: pointer;
    color: var(--text-muted); font-family: inherit; font-size: var(--text-xs);
    padding: 2px 8px; min-height: 0; min-width: 0; border-radius: var(--radius-full);
  }
  .bc-more:hover { color: var(--text-primary); background: var(--bg-hover); }
  /* Bolha de usuário MINI — mesma linguagem do chat (UserBubble: --bubble-user, canto reto embaixo
     à esquerda, na MESMA margem da resposta), em escala de card. Substitui o texto cru muted que
     não se distinguia da resposta. */
  .bc-user {
    align-self: flex-start; max-width: 85%;
    font-size: 13px; line-height: 1.45; color: var(--text-primary);
    background: var(--bubble-user);
    padding: 5px 10px; border-radius: 12px 12px 12px 4px;
    white-space: pre-wrap; word-break: break-word; margin: 0;
  }
  .bc-pending { opacity: 0.55; }
  /* Não é fala de ninguém: é aviso do sistema. Sem bolha, tinta apagada. */
  .bc-sub { background: none; padding: 2px 0; font-size: 12px; color: var(--text-muted); }
  /* Recado de par: entra como "recebido" (esquerda, canto reto embaixo-esquerda), tinta accent —
     espelho compacto do .bubble.peer do chat. Aviso de grupo troca o acento pra warning. */
  .bc-peer {
    align-self: flex-start;
    display: flex; flex-direction: column; gap: 2px;
    background: var(--accent-dim);
    border: 1px solid color-mix(in srgb, var(--accent) 45%, transparent);
    border-radius: 12px 12px 12px 4px;
  }
  .bc-peer-chip { font-size: 10.5px; font-weight: 600; color: var(--accent); }
  .bc-peer-text { margin: 0; }
  .bc-peer-group { border-color: color-mix(in srgb, var(--warning) 45%, transparent); }
  .bc-peer-group .bc-peer-chip { color: var(--warning); }
  .bc-peer-external { border-color: color-mix(in srgb, var(--error) 45%, transparent); }
  .bc-peer-external .bc-peer-chip { color: var(--error); }
  .bc-typing { color: var(--text-secondary); font-size: var(--text-xs); font-style: italic; }
  /* Pergunta pendente: tinta de fundo no vocabulário awaiting (--pill-input-*) — listra lateral
     é ban; a tinta preenche o bloco e lê melhor com o card estreito. */
  .bc-question {
    background: var(--pill-input-bg);
    border-radius: var(--radius-sm);
    padding: 6px 10px; font-size: var(--text-xs);
  }
  .bc-options { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 6px; }
  .bc-opt { font-size: var(--text-xs); padding: 3px 10px; border-radius: var(--radius-full); border: 1px solid var(--border-default); background: var(--surface-raised); color: var(--text-primary); cursor: pointer; }
  .bc-opt:hover:not(:disabled) { background: var(--bg-hover); }
  .bc-opt:disabled { opacity: 0.5; cursor: default; }
  .bc-recovery {
    display: grid; grid-template-columns: 24px minmax(0, 1fr); gap: var(--space-2);
    padding: var(--space-3); border: 1px solid color-mix(in srgb, var(--error) 28%, transparent);
    border-radius: var(--radius-md); background: color-mix(in srgb, var(--error) 6%, transparent);
    color: var(--text-secondary); font-size: var(--text-xs);
  }
  .bc-recovery-icon {
    display: grid; place-items: center; width: 24px; height: 24px; border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--error) 14%, transparent); color: var(--error); font-weight: 700;
  }
  .bc-recovery-copy { display: flex; flex-direction: column; gap: 2px; min-width: 0; line-height: 1.4; }
  .bc-recovery-copy b { color: var(--text-primary); font-weight: 600; }
  .bc-recovery-action {
    grid-column: 2; justify-self: start; min-height: 0; padding: 5px 9px;
    border: 0; border-radius: var(--radius-sm); background: var(--accent); color: var(--text-inverse);
    font: inherit; font-weight: 600; cursor: pointer;
  }
  .bc-recovery--send { position: relative; margin: 0 var(--space-3) var(--space-3); }
  .bc-recovery-dismiss {
    position: absolute; top: 5px; right: 5px; width: 26px; height: 26px; min-width: 0; min-height: 0;
    border: 0; border-radius: var(--radius-sm); background: transparent; color: var(--text-muted); cursor: pointer;
  }
  .bc-recovery-dismiss:hover { background: var(--bg-hover); color: var(--text-primary); }
  /* Input FANTASMA: 15 cards × 15 inputs com borda = 15 alvos competindo. Borda real só no
     hover/focus. */
  .bc-foot {
    display: flex; flex-direction: column; gap: 4px;
    padding: var(--space-2) var(--space-4) var(--space-3);
    border-top: 1px solid var(--border-subtle);
  }
  /* Modelo + contexto da sessão (statusline cacheada): o contexto do que este composer alcança. */
  .bc-meta {
    display: flex; gap: 10px; font-size: var(--text-xs); color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }
  .bc-ctx-warn { color: var(--warning); }
  .bc-inrow { display: flex; gap: 6px; align-items: flex-end; }
  /* Ferramentas do composer (anexo/mic): fantasmas como o input — borda só em interação. */
  .bc-tool {
    width: 28px; height: 28px; flex-shrink: 0; padding: 0;
    display: flex; align-items: center; justify-content: center;
    background: none; border: 0; border-radius: var(--radius-md);
    font-size: 14px; cursor: pointer; min-height: 0; min-width: 0;
    opacity: 0.7; transition: opacity 120ms var(--ease-out), background 120ms var(--ease-out);
  }
  .bc-tool:hover:not(:disabled) { opacity: 1; background: var(--bg-hover); }
  .bc-tool:disabled { opacity: 0.4; cursor: default; }
  /* Gravando: o vocabulário de erro/atenção já usa --error pra "olha aqui". */
  .bc-tool.bc-rec { opacity: 1; background: color-mix(in srgb, var(--error) 18%, transparent); }
  .bc-attach { display: flex; flex-wrap: wrap; gap: 4px; }
  .bc-att {
    display: inline-flex; align-items: center; gap: 4px; max-width: 100%;
    font-family: inherit; font-size: var(--text-xs); color: var(--text-secondary);
    background: var(--surface-raised); border: 1px solid var(--border-subtle);
    border-radius: var(--radius-full); padding: 2px 8px; cursor: pointer;
    min-height: 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .bc-att:hover { border-color: var(--error); color: var(--text-primary); }
  .bc-foot textarea {
    flex: 1; resize: none; min-height: 28px; max-height: 72px; font: inherit; font-size: 12px;
    background: var(--surface-raised); color: var(--text-primary);
    border: 1px solid transparent; border-radius: var(--radius-md); padding: 6px 10px;
    transition: border-color 120ms var(--ease-out);
  }
  .bc-foot textarea::placeholder { color: var(--text-muted); }
  .bc-foot:hover textarea { border-color: var(--border-subtle); }
  .bc-foot textarea:focus { border-color: var(--accent); outline: none; }
  .bc-send { width: 28px; border-radius: var(--radius-md); border: 0; background: var(--accent); color: var(--text-inverse); cursor: pointer; }
  .bc-send:disabled { opacity: 0.4; cursor: default; }
  .bc-arbiter {
    min-height: 32px; border: 1px solid var(--border-default); border-radius: var(--radius-md);
    background: transparent; color: var(--text-secondary); font: inherit; font-size: var(--text-xs); cursor: pointer;
  }
  .bc-arbiter:hover:not(:disabled) { background: var(--bg-hover); }
  .bc-arbiter:disabled { opacity: 0.4; cursor: default; }
</style>
