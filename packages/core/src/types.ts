export type State = 'working' | 'idle' | 'awaiting_input' | 'dead';

export interface LoopHistoryEntry {
  n: number;
  ts: number;
  check_exit: number | null;
  tail: string;
}

export interface LoopState {
  goal: string;
  check_cmd: string | null;
  max_iters: number;
  require_branch: boolean;
  status: 'running' | 'paused_awaiting' | 'done_claimed' | 'done' | 'stopped' | 'exhausted' | 'failed';
  iter: number;
  history: LoopHistoryEntry[];
  started_ts: number;
  ended_ts: number | null;
  ended_reason: string | null;
}

// Qual Adapter dirige a sessao (app.adapters.get_adapter no backend). "claude" e o default;
// "codex" identifica as criadas via registry.create_codex; "pi" as detectadas pelo processo do
// pane (registry.provider_of_pane); "kimi" idem ao pi (pane tmux, transcript tardio); "omp" e o
// oh-my-pi, fork do pi — mesmo transcript, mas a pergunta ao usuario vem da tool `ask`. O front usa
// isto pra esconder controles Claude-only (picker de /model, slash-commands) e pra rotular a
// sessao (lib/format.providerName). "orq" é a linha do orquestrador sem LLM (skill orquestrar-auto): só leitura, sem pane.
// "antigravity" é o Antigravity CLI do Google (`agy`), no tmux como o Pi e o Kimi.
// "opencode" conversa pelo servidor do Hangar sempre; o `headless` da linha só diz se há um terminal aberto nela.
// Tipo nomeado porque a mesma uniao viaja pela cadeia de criacao (CreateSessionSheet -> handleCreate
// das duas views -> api.createSession): quando o Pi entrou, as copias literais ficaram pra tras.
export type Provider = 'claude' | 'codex' | 'pi' | 'kimi' | 'omp' | 'antigravity' | 'opencode' | 'orq';

/** Um servidor da sessão: a porta e quem escuta nela (`process` = nome curto do executável). */
export interface PortEntry {
  port: number;
  process: string;
  pid: number;
  /** Outro processo, fora da sessão, também escuta nesta porta: `localhost:<port>` pode cair nele. */
  shared?: boolean;
}

/** Etiqueta do grupo (`pair_tag` da linha), gravada no grupo pela máquina dona. Cor é chave de `TAG_COLORS`. */
export interface GroupTag { label: string | null; color: import('./tags').TagColor | null }

export type ToolFamily = 'read' | 'edit' | 'create' | 'search' | 'run' | 'agent' | 'mcp' | 'web' | 'other';
/** O que a sessão faz agora (`current_tool` da linha): família, nome da ferramenta e um alvo curto, nunca o argumento. */
export interface CurrentTool { family: ToolFamily; name: string; target: string | null }

/** Melhorias opcionais da lista de sessões; todas nascem desligadas. Os nomes valem no nativo, no Expo e na telemetria. */
export const ROW_OPTIONS = ['waiting_group_on_top', 'group_colors', 'machine_remote_only', 'group_rows_trim', 'row_ask_fill', 'collapsed_summary',
  'filter_chips', 'row_compact', 'collapse_all', 'current_tool'] as const;
export type RowOption = typeof ROW_OPTIONS[number];

export interface SessionInfo {
  /** Ambiente da comparação que abriu a sessão; preenchido, ela é da Bancada e fica fora das listas. */
  bench_env?: string | null;
  interaction_id?: string | null;
  /** Formulário da pergunta aberta (AskUserQuestion, também a segurada pelo plugin), com o ID dele:
   *  o card responde pelo `/answer`, como o passo a passo do chat. */
  ask_form?: AskQuestionPayload | null;
  codex_account?: string | null;
  codex_home?: string | null;
  name: string;
  cwd?: string;
  jsonl?: string | null;
  lifecycle_id?: string | null;
  provider?: Provider;
  // Claude ou Codex sem terminal: processo gerenciado pelo Hangar, sem pane. Painel de terminal,
  // espelho e shell não existem nessa sessão.
  headless?: boolean;
  state: State;
  last_activity?: number | null;
  /** Resposta final mais recente; só viaja na lista enquanto a sessão está parada. */
  last_reply?: string | null;
  last_reply_at?: number | null;
  // Vínculo nome<->transcript confiável? false = claude manual sem --session-id (chute mtime) ->
  // marca "sem id" e bloqueia o chat (evita mostrar/trocar a conversa errada).
  tracked?: boolean;
  branch?: string | null;   // branch git atual do cwd (mostrada na lista de sessões)
  /** cwd é uma worktree ligada (`.git` arquivo) — marcador ⧉ ao lado da branch nas duas listas. */
  worktree?: boolean;
  /** Raiz da worktree onde o agente está agora (transcript/comandos), não onde a sessão abriu. */
  worktree_path?: string | null;
  /** Estava numa worktree que já foi apagada. */
  worktree_gone?: boolean;
  /** Raiz do repositório onde o agente trabalha quando saiu do da pasta de abertura; o git da sessão é lido ali. */
  git_cwd?: string | null;
  /** Nome sugerido para a sessão de nome genérico; some quando a pessoa renomeia ou diz "agora não". */
  rename_suggestion?: string | null;
  /** A sugestão saiu com pouco contexto: o servidor gera outra na próxima mensagem da pessoa. */
  rename_weak?: boolean;
  /** Texto curto sob o nome no cabeçalho da conversa: escrito pela pessoa, por um agente ou pelo ppc. */
  description?: string | null;
  /** Descrição sugerida junto com o nome; só é gravada se a pessoa aceitar a sugestão. */
  description_suggestion?: string | null;
  /** Fora da lista principal (oculta à mão ou parada além do prazo); o servidor só manda quando é `true`. */
  hidden_from_list?: boolean;
  /** Sem processo vivo; acorda na próxima mensagem. O servidor só manda quando é `true`. */
  asleep?: boolean;
  /** Tarefa agendada que abriu a sessão ou manda pedidos a ela; só na lista do dono. `next_run_at` nulo: tarefa sem próxima execução. */
  scheduled?: { task: string; name: string; next_run_at: string | null } | null;
  /** Troca de agente pedida e ainda não concluída; o servidor só manda enquanto existe. */
  handoff?: SessionHandoff | null;
  /** Portas TCP em LISTEN dos processos da sessão, por porta; só na lista do dono, e ausente quando não há. */
  ports?: PortEntry[];
  /** Mensagens esperando no painel da fila; o servidor não manda o zero. */
  queue_waiting?: number;
  /** Subagentes rodando agora; o servidor não manda o zero. */
  subagents_running?: number;
  /** Época em segundos do começo do subagente mais antigo rodando; ausente sem nenhum. */
  subagents_since?: number;
  /** Onde a sessão adormecida reabre ao acordar. */
  wake_surface?: 'terminal' | 'headless';
  /** Servidores MCP criados por plugin (`$.tool.register`); a pele 'terminal' deixa as chamadas deles fora da dobra. */
  plugin_tool_servers?: string[] | null;
  // Linhas adicionadas/removidas no working tree vs HEAD (git diff --numstat, staged+unstaged;
  // untracked não conta). null = cwd sem repo ou repo sem commit nenhum -> sem badge.
  git_added?: number | null;
  git_removed?: number | null;
  git_dirty?: number | null;
  // Commits que faltam enviar (ahead) e trazer (behind) vs o upstream. null sem upstream real,
  // então "0" e "não dá pra comparar" não se confundem -> sem seta nas duas listas.
  git_ahead?: number | null;
  git_behind?: number | null;
  // Estado vivo detalhado, pra a linha ser acionável sem abrir a sessão (feature #1):
  label?: string | null;       // working: texto do spinner
  startup_steps?: string[];    // saída do lançador, em ordem, antes de abrir a conversa
  question?: string | null;    // awaiting_input: a pergunta
  pending_questions?: number;
  /** A resposta final terminou com opções em letras para a pessoa; o estado segue `idle`. O servidor não manda o falso. */
  awaiting_reply?: boolean;
  /** Pedido aberto da sessão ao dono; `at` (epoch em segundos) o identifica e `replies` são as respostas sugeridas (a tela mostra a última). */
  owner_ask?: { reason: string; at: number; replies?: string[] } | null;
  options?: string[] | null;   // awaiting_input: rótulos das opções
  // True quando "working" ha mais de CP_STALL_SECONDS sem avancar (feature #7: watchdog de travada) —
  // so tinge a linha; o servidor (vigia do Rust) e quem decide o push.
  stalled?: boolean;
  // Problema DESTA sessão que o app mostra em vez de esconder. Vem como CÓDIGO do backend e é
  // traduzido aqui (regra de i18n). Hoje só 'codex_hooks_nao_aprovados': sessão Codex com turno
  // andando no rollout e nenhum marcador de estado — sem isto ela apareceria ociosa trabalhando.
  problema?: string | null;
  // Só na resposta do POST /api/sessions: avisos da reconciliação da conta (plugin ligado sem
  // instalação, /model desfeito pelo principal). Texto já pronto do backend; a Sidebar mostra em flash.
  avisos?: string[];
  // Feature #8 (rate-limit radar): banner de limite de uso detectado no pane (best-effort). limit_reset
  // = horario cru do reset ("3pm"/"15:30"), pro chip "limitado · HH:MM".
  limited?: boolean;
  limit_reset?: string | null;
  // Feature #12 (encadeamento de sessao): nome da sessao ALVO se ha um vinculo 'then' armado
  // ("quando terminar -> enviar pra"), null senao. So o alvo (indicador na lista); o texto do prompt
  // fica no backend, so exposto na hora de setar/limpar.
  then_target?: string | null;
  pair_peers?: string[] | null; // grupo de trabalho ativo: os OUTROS membros (2 sessões = lista de 1)
  pair_gid?: string | null;     // id estável do grupo (cluster da lista agrupa por ele)
  pair_task?: string | null;    // rótulo do grupo (ex: ABC-1234) pro header do cluster
  pair_owner?: string | null;   // identificador da máquina dona do grupo entre máquinas; ausente = grupo de uma máquina só
  pair_tag?: GroupTag | null;   // etiqueta do grupo gravada pela dona; ausente = sem etiqueta ou servidor antigo; ler por `headerTag`
  current_tool?: CurrentTool | null; // só com `working`: a ferramenta em uso, já saneada pelo servidor
  linked_by?: string | null;    // sessão que abriu esta como filha ligada (está em pair_peers)
  orphaned_from?: string;       // pai que esta filha ligada perdeu (fechou ou morreu); ela segue aberta, sem linked_by
  subagent?: boolean;           // filha ligada fora da lista de sessões, vista só de dentro da conversa de `linked_by`; ler por `isSubagent`
  opened_as?: string;           // nome com que o subagente abriu (o da chamada na conversa do pai); ausente se não mudou de nome
  auto_continue_off?: boolean;  // o dono desligou o continuar sozinho depois de queda passageira; ausente = ligado
  pair_lead?: string | null;    // sessão que formou o grupo (é esta ou está em pair_peers): a principal da aba
  // Linha do orquestrador sem LLM: nome da sessão do árbitro atual, para onde o botão
  // "Falar com o árbitro" leva. null enquanto o árbitro não está registrado.
  orq_arbiter?: string | null;
  // Statusline crua da sessão (cache ~20s no backend) — o card do board/canvas parseia com
  // parseStatusLine (modelo/contexto no composer; ⚡5h/📅7d na RateStrip). Chat usa a versão ao vivo.
  status_line?: string | null;
  // Contexto lido do transcript pela lista do Rust (Claude e Antigravity); vence a statusline no anel.
  context?: { used: number; 'window': number; compact_at?: number; compact_auto?: boolean } | null;
  // Id do modelo em uso na sessão Claude (`claude-opus-5-5[1m]`) ou Antigravity (`gemini-4-neon-low`): dá nome à
  // pílula quando a statusline não é a do Hangar ou ainda não chegou.
  model?: string | null;
  // Esforço em uso na sessão Claude, resolvido pela lista do Rust; vence o da statusline.
  effort?: string | null;
  // Custo da sessão Claude ou OpenCode em US$ dito pelo servidor; vence o 💵 da statusline.
  cost_usd?: number | null;
  // Janelas de uso que valem para o modelo da sessão OpenCode (Go ou limite de gasto do Console); vencem as da statusline.
  usage_windows?: { label: string; pct: number; reset_ts?: number | null }[];
  // Feature loop runner (Task 9+): estado de um loop autônomo por sessão
  loop_status?: LoopState['status'] | null;
  loop_iter?: number | null;    // iteração atual dentro do loop
  loop_max?: number | null;     // máximo de iterações permitidas
  // Progresso do plano em execução nesta sessão (list/plan.rs). null = sem plano.
  plan_name?: string | null;        // nome do plano em execução
  plan_task?: number | null;        // Task atual (ordinal, 1-based)
  plan_task_total?: number | null;
  plan_done?: number | null;        // steps marcados
  plan_total?: number | null;
  plan_complete?: boolean | null;
  plan_tasks?: [number, number][] | null;   // (done,total) por Task — alimenta a barra segmentada
  // true = o usuário escolheu "nenhum plano". Distinto de "não há plano": mantém o painel montado
  // (é lá que mora o seletor pra desfazer a escolha).
  plan_hidden?: boolean | null;
  // Motor de modelo desta sessão (nome no engines.json). null/undefined = conta Anthropic.
  engine?: string | null;
  engine_account?: string | null;
  engine_binding?: string | null;
  codex_service_tier?: string | null;
  // Conta da sessão como ID do /api/cotas ("claude:<dir>", "chave:<motor>") — a pílula de cota do
  // topo mostra o uso da conta da sessão ATIVA. null = não dá pra saber (kimi/pi sem motor).
  conta?: string | null;
  // Há convite ativo desta sessão para outra pessoa: selo nas duas listas.
  shared?: boolean;
  // Nome do convidado que criou a sessão; ausente/null = dono do servidor.
  owner?: string | null;
  // Linha vista por convite: `share` = acesso completo, `pair` = par externo só leitura.
  guest_kind?: 'share' | 'pair' | null;
  // Linha de fora em `pair`: o pedido de acesso completo que eu fiz ao dono.
  access_request?: 'pending' | 'declined' | null;
  // Pares de fora do grupo desta sessão: `pair_externals` é a lista; `pair_external` é só o
  // primeiro, mantido para cliente antigo. Leia por `pairExternals()`.
  pair_externals?: PairExternal[] | null;
  pair_external?: LegacyPairExternal | null;
}

export type PairLevel = 'full' | 'view';
// `level`: o que esta sessão dá à de fora; `pending`: o par está em `full` e esta sessão ainda
// não foi liberada (entrou no grupo por agente); `requested`: a outra pessoa pediu acesso completo.
export interface PairExternal { alias: string; owner: string; session: string; address: string; level: PairLevel; pending: boolean; requested?: boolean; person?: PairPerson | null }
// A pessoa da empresa do outro lado do par ou do convite; `display_name` vazio = só a conta. Ausente = par que não
// veio da empresa: vale o nome de sempre. A foto sai da lista de membros da empresa.
export interface PairPerson { account: string; display_name: string; org_slug: string }
export type LegacyPairExternal = Pick<PairExternal, 'alias' | 'owner' | 'session'> & Partial<PairExternal>;

// Detalhe do plano (GET /api/sessions/{name}/plan, Task 5): granularidade de Task/Step que o
// SessionInfo.plan_* não carrega (aquele é o resumo pra chip/barra na lista). 404 = sem plano ativo.
// `idx` é a posição 0-based do step na ordem do DOCUMENTO (não dentro da Task): é a chave que o
// POST /plan-step devolve pro backend, porque título repete entre Tasks.
export interface PlanStep { title: string; done: boolean; manual: boolean; idx: number }
export interface PlanTask { title: string; done: number; total: number; steps: PlanStep[] }
export interface PlanDetail {
  name: string; path: string;
  stem: string;              // nome do arquivo sem .md — reabre o plano pra marcar/arquivar
  task: number; task_total: number;
  done: number; total: number; complete: boolean;
  tasks: PlanTask[];
  markdown: string;
}

// Sessão marcada com o servidor de origem (visão agregada multi-servidor).
export interface AggSession extends SessionInfo {
  serverId: string;
  serverLabel: string;
  serverColor: string;
  // A linha veio de um servidor de convite: é a sessão de outra pessoa, compartilhada com você.
  serverInvite?: boolean;
  // Do evento `tags` da lista; `null` = servidor sem etiqueta ou versão antiga.
  machineTag?: import('./tags').Tag | null;
  // Conta da linha (`conta`) como o servidor a mostra; `null` = conta desconhecida ou sem evento.
  accountTag?: import('./tags').AccountBadge | null;
  // Sessão de fora posta no grupo local por `placeExternalRows`; `serverId` continua o da entrada
  // do convite (é por ela que a sessão é chamada).
  outside?: OutsideMark;
}
export interface OutsideMark { alias: string; owner: string; localServerId: string; localSession: string; person?: PairPerson | null }

// Candidato de resume: um transcript <uuid>.jsonl do cwd que a sessão "sem id" poderia retomar.
export interface ResumeCandidate {
  session_id: string;
  mtime?: number | null;
  preview: string;         // 1ª msg de usuário da conversa (pra reconhecer qual é)
  in_use: boolean;         // já é o transcript de outra sessão viva -> retomar aqui roubaria
}

// Resposta do /resume: ou a sessão já religada, ou (caso ambíguo) os candidatos pra confirmar.
export type ResumeResult = SessionInfo | { ambiguous: true; candidates: ResumeCandidate[] };

/** Trecho de um Edit/Write como o Claude Code gravou: posição real no arquivo e linhas em formato de diff. */
export interface PatchHunk { old_start: number; new_start: number; lines: string[] }

export interface ChatEvent {
  queued_delivered?: boolean | null;
  queued_confirmed?: boolean | null;
  /** Aceita com a sessão parada: não está na fila interna do Claude, só falta o registro real. */
  queued_consumed?: boolean | null;
  /** Mandada "Na conversa": a bolha fica na conversa, fora do painel da fila. */
  queued_conversation?: boolean | null;
  /** Só em bolha "queued-": relógio da entrada (epoch s), pra ordenar quando chega ao vivo. */
  queued_ts?: number | null;
  // `thinking` = resumo do raciocínio. Só chega quando a sessão foi aberta com o resumo ligado
  // (settings.json["showThinkingSummaries"]); no Pi e no Kimi o texto é o raciocínio cru.
  // `notice` = aviso de sistema (turno interrompido e afins): o `text` traz um CÓDIGO
  // (`interrupted`, `turn_aborted`), e a frase é da interface — o servidor não manda texto de tela.
  // `handoff` = divisor da troca de agente: a conversa seguiu noutro modelo a partir daqui (campos em `handoff`).
  // `work` = resumo de um trecho de ferramentas, só na página antiga pedida com resumo (campos em `work`).
  kind: 'user_msg' | 'assistant_msg' | 'tool_use' | 'tool_result' | 'thinking' | 'notice' | 'handoff' | 'work';
  id: string;
  /** Só na sessão do orquestrador sem LLM: a linha do tempo enriquecida (recado, avanço, descarte). */
  orq?: OrqEntry | null;
  text?: string | null;
  tool_name?: string | null;
  tool_input?: Record<string, unknown> | null;
  tool_use_id?: string | null;
  result?: string | null;
  is_error?: boolean | null;
  /** Só em tool_result de Edit/Write do Claude. Ausente nos outros providers e em arquivo novo. */
  patch?: PatchHunk[] | null;
  /** Só em tool_result do Agent lançado em segundo plano: o id do subagente, do campo estruturado. */
  bg_agent_id?: string | null;
  ts?: number | null;
  // Cache de prompt (só em assistant_msg): tokens lidos do cache + janela de expiração em segundos.
  // O TTL vem medido do usage do transcript (1h ou 5min), não suposto.
  cache_read?: number | null;
  cache_ttl_s?: number | null;
  image_count?: number | null;   // imagens coladas no terminal -> busca lazy em /transcript-image
  desistiu?: boolean | null;     // só em bolhas "queued-" e "held-" (não em evento real): entrega
                                 // dada como perdida — a TUI engoliu as teclas ou o hook barrou o prompt
  hook_error?: string | null;    // só em bolha "held:": o que o hook escreveu ao barrar o prompt
  /** Só em aviso da CLI do Claude: presente (mesmo vazio) faz do evento um aviso; sem `key` não pode ser ignorado. */
  notice_meta?: {
    key?: string; subject?: string; count?: number; level?: 'error';
    /** O botão do aviso: reinstalar o plugin `plugin` ou consertar o hook. */
    action?: string; plugin?: string;
    /** Nota de conserto de hook: de qual aviso, de qual tentativa, em que estado e em qual sessão. */
    fix_of?: string; attempt?: number; state?: string; child?: string;
    /** Nota do continuar sozinho (`kind: "auto_continue"`): horários em segundos, `code` do desfecho, `cause` do reboot. */
    kind?: string; stopped_at?: number; continued_at?: number; code?: string; cause?: string;
    /** Nota da escolha do modo noite (`kind: "night_choice"`); o formato é o `NightChoiceMeta` de `night.ts`. */
    report_id?: string; choice_id?: string; at?: number; question?: string; answer?: string | null; options?: string[]; changed_to?: string | null;
  } | null;
  /** Só em notice `skill_loaded`: a skill que o harness injetou como fala do usuário. */
  skill?: { name: string; path?: string | null; body: string } | null;
  /** Só em `thinking` do Claude: frase de andamento, que a tela mostra como fala (ver `isProgressUpdate`). */
  progress_update?: boolean | null;
  /** Só no aviso `compacted` de compactação automática do Claude: os tokens da conversa quando ela compactou. */
  compacted_tokens?: number | null;
  /** Só no divisor da troca de agente: de qual agente e modelo para qual. */
  handoff?: HandoffDivider | null;
  /** Só em `work`: o que o trecho fez. O `id` do evento é o do primeiro item dele. */
  work?: WorkSummary | null;
}

/** Raciocínios e chamadas de um trecho, contados pelo servidor; o detalhe vem por `getWorkDetail`. */
export interface WorkSummary {
  /** Id do último item do trecho. */
  to: string;
  thoughts: number;
  read: number;
  searched: number;
  edited: number;
  created: number;
  ran: number;
  other: number;
  failures: number;
  memories: number;
}

/** Os dois lados do divisor da troca de agente. */
export interface HandoffDivider {
  from_provider?: string | null;
  from_model?: string | null;
  to_provider?: string | null;
  to_model?: string | null;
  to_effort?: string | null;
  /** A origem tinha imagens que o novo agente não recebeu. */
  images_omitted?: boolean;
}

/** Troca de agente pedida pelo seletor de modelos: esperando o turno acabar, em curso ou que falhou. */
export interface SessionHandoff {
  state: 'waiting' | 'running' | 'failed';
  provider: string;
  model?: string | null;
  effort?: string | null;
  account: string;
  /** Código do motivo, só em `failed`. */
  code?: string | null;
  /** Presente = mudança de máquina (id que a máquina de destino informa), não troca de agente. */
  machine?: string | null;
  move_id?: string | null;
  move_phase?: MachineMovePhase | null;
  /** O que a falha não conseguiu desfazer. */
  not_undone?: string[];
  /** A máquina de destino não responde durante a abertura: a sessão fica parada aqui. */
  uncertain?: boolean;
}

export type MachineMovePhase = 'checking' | 'waiting_idle' | 'parked' | 'packed' | 'sent' | 'opening'
  | 'closing_source' | 'complete' | 'restoring' | 'rolled_back' | 'failed';

export interface CodexCommand {
  id: string;
  process_id: string;
  command: string;
  started_at: number;
  background: boolean;
}

export interface CodexSubagent {
  agent_path: string | null;
  activity_revision?: number;
  state: 'running' | 'finished' | 'failed' | null;
  ended_at: number | null;
  can_message: boolean;
  message_blocked: string | null;
}
export type CodexSubagents = Record<string, CodexSubagent>;

export interface StateEvent {
  codex_subagents?: CodexSubagents;
  codex_commands?: CodexCommand[];
  interaction_id?: string | null;
  codex_service_tier?: string | null;
  codex_buffering?: boolean;
  codex_mode?: 'default' | 'plan' | null;
  claude_permission_mode?: string | null;
  claude_previous_non_plan?: string | null;
  /** Claude sem terminal com `ExitPlanMode` aguardando aprovação: o plano que será aprovado. */
  claude_plan_pending?: { plan: string; path: string | null; tool_use_id: string | null } | null;
  headless?: boolean;         // Claude/Codex sem terminal (vem do stream da sessão, não da lista)
  /** Sem terminal: o processo está desatualizado ("config" = MCP/settings da conta mudaram
   *  depois de ele subir) e a tela oferece Recarregar. */
  recarregar_motivo?: string | null;
  session: string;
  state: State;
  label?: string | null;
  /** Nota passageira sobre o turno que acabou ("Um hook parou o turno"), para a linha de fim de turno. */
  turn_note?: string | null;
  question?: string | null;
  options?: string[] | null;
  status_line?: string | null; // raw bottom chrome from the pane, shown as-is
  overlay?: boolean;            // overlay so-TUI aberto (/status, /config, /help, picker) -> espelho do pane
  login?: boolean;             // sessao na tela de welcome/login do Claude Code -> avisa + abre o espelho
  // Feature #8 (rate-limit radar): banner de limite de uso no pane (best-effort). limit_reset = horario
  // cru do reset ("3pm"/"15:30"), ou null.
  limited?: boolean;
  limit_reset?: string | null;
  // Loop runner: campos no SSE DA SESSÃO (chip do header do chat) — o Chat NÃO usa o
  // sessionsStore pra isso (reter o store no mobile abria N streams de lista e derrubava
  // a conexão do celular; regressão real revertida).
  loop_status?: LoopState['status'] | null;
  loop_iter?: number | null;
  loop_max?: number | null;
  // Código de problema (mesmo vocabulário do SessionInfo.problema) + detalhe cru do processo.
  // Hoje só a sessão Claude sem terminal publica.
  problema?: string | null;
  problema_detalhe?: string | null;
  // Comandos de background que a sessão deixou rodando com o turno já encerrado. Vazio no caso
  // normal: só vem quando a TUI diz que é isso que a segura, e é o que distingue "parada com um
  // comando pendurado" de "trabalhando".
  shells?: ShellVivo[];
}

export interface ShellVivo {
  pid: number;
  cmd: string;
  desde?: number | null;   // epoch em SEGUNDOS (não ms), como o backend manda
}

// Evento SSE `preview` (app/preview.py): texto em voo, full-replace. md = veio do sidecar do
// agente (markdown cru); full = bloco inteiro (não raspagem parcial do pane).
export interface PreviewEvent { text?: string; md?: boolean; full?: boolean; vivo?: boolean }

// Faixa de estatísticas da sessão (evento SSE `stats`, app/stats.py). Todos os campos
// além de turns/steps/in_tok/out_tok são opcionais — o front só desenha o que veio.
// Tempos/velocidade são aproximados por construção (o front prefixa "~").
export interface StatsEvent {
  turns: number;
  steps: number;
  in_tok: number;
  out_tok: number;
  llm_ms?: number;
  tool_ms?: number;
  tok_s?: number;
  cache_pct?: number;
  ttft_ms?: number;
  // Velocidade da resposta em voo (ou da última) e das últimas 10 chamadas. `tok_s_exact`: medida
  // no stream, sem a espera pelo primeiro token; ausente, é a reserva do transcript ("~").
  tok_s_now?: number;
  tok_s_recent?: number;
  tok_s_exact?: boolean;
}

export interface CommandInfo {
  name: string;
  display: string;                 // forma exibida, ex: "/clear"
  description?: string | null;
  argumentHint?: string | null;    // dica de argumento, ex: "<ambiente>"
  source: 'builtin' | 'skill' | 'plugin';
  destructive?: boolean;           // exige confirmação antes de enviar
}

// ── Workflows (painel estilo /workflows do terminal) ────────────────────────
export interface WorkflowSummary {
  runId: string;
  name: string;
  status: string; // completed | killed | running
  agentCount: number;
  phaseCount: number;
  totalTokens: number;
  durationMs: number;
  startTime: number;
  running: boolean;
}

export interface WorkflowAgent {
  agentId: string | null;
  label: string | null;
  phaseTitle: string | null;
  state: string | null; // done | error | progress
  model: string | null;
  tokens: number;
  durationMs: number;
  toolCalls: number;
  lastToolName: string | null;
  lastToolSummary: string | null;
  resultPreview: string | null;
}

// Subagente solto (tool Agent), lido do transcript dele em <session-dir>/subagents/.
export interface SubagentRun {
  agentId: string;
  agentPath?: string | null;
  nickname?: string | null;
  agentType: string | null;
  // A frase curta dada no lançamento (Claude). Servidor antigo não manda.
  description?: string;
  prompt: string | null;
  startedAt: string;
  updatedAt: string;
  mtime: number;
  toolCalls: number;
  tools: { name: string; count: number }[];
  recent: { name: string; target: string }[];
  lastText: string;
  state?: 'running' | 'finished' | 'failed' | null;
  failed?: boolean;
  endedAt?: string | null;
  canMessage?: boolean;
  messageBlocked?: string | null;
  problema?: string | null;
  // So o Kimi manda: o wire dele registra o fim do turno do proprio subagente. Ausente (Claude) =
  // "nao da pra saber por aqui" — quem decide la e o tool_result no transcript do pai.
  finished?: boolean;
  // O subagente existe mas o transcript dele nao deu pra ler agora (permissao, disco). Os outros
  // campos vem zerados: `toolCalls: 0` aqui NAO quer dizer "nao chamou nada", quer dizer "nao sei".
  ilegivel?: boolean;
  // Modelo que respondeu (Claude). Num motor o apelido pedido no Agent ("opus") não é o que roda.
  model?: string;
  // Transcript do subagente nos MESMOS ChatEvent do chat (so com ?events=N).
  events?: ChatEvent[];
}

export interface WorkflowAgentDetail {
  agentId: string;
  label: string;
  phaseTitle: string | null;
  state: string | null;
  model: string | null;
  tokens: number;
  durationMs: number;
  toolCalls: number;
  prompt: string | null;
  result: string | null;
  tools: { name: string; count: number }[];
  lastToolName: string | null;
  lastToolTarget: string | null;
}

export interface WorkflowDetail {
  runId: string;
  name: string;
  status: string;
  totalTokens: number;
  durationMs: number;
  summary: string | null;
  phases: { title: string | null; detail: string | null }[];
  agents: WorkflowAgent[];
}

// ── Config dirs do Claude (~/.claude, alternativas) ────────────────────────
export interface ConfigDirInfo {
  path: string;
  label: string;
  active: boolean;
}

// ── Scanner de pastas ───────────────────────────────────────────────────────
export interface FsRoot {
  name: string;   // basename da raiz (vira o rótulo do chip)
  path: string;   // caminho absoluto da raiz liberada
}

export interface FsEntry {
  name: string;
  path: string;
  is_git: boolean;
  has_claude_md: boolean;
  mtime?: number | null;
}

// Estado de falha da varredura, mapeado pra uma mensagem visível na UI.
export type FsScanError =
  | 'permission_denied'
  | 'unreadable'
  | 'root_not_allowed'
  | 'invalid_path'
  | 'not_found'
  | 'unknown';

export interface FsScanResult {
  entries: FsEntry[];
  error?: FsScanError | null;
}

// ── AskUserQuestion (stepper nativo multi-pergunta) ─────────────────────────
export interface AskOption { label: string; description: string; preview?: string }
export interface AskQuestionItem {
  id?: string;
  header: string;
  question: string;
  multiSelect: boolean;
  options: AskOption[];
  isOther?: boolean;
  isSecret?: boolean;
}
export interface AskQuestionPayload {
  interaction_id?: string | null;
  is_async?: boolean;
  questions: AskQuestionItem[];
  /** Outras chamadas do mesmo turno esperando depois desta (o Claude Code as abre juntas). */
  more_after?: number;
  provider?: Provider;
  request_id?: string | number;
  /** Antigravity sem terminal e OpenCode: a resposta volta por um formulário, que aceita texto livre na múltipla escolha. */
  form?: boolean;
}
export type AnswerItem = { question_id?: string } & (
  | { kind: 'option'; indices: number[]; multi: boolean; labels: string[] }
  | { kind: 'text'; value: string; type_index: number; labels: string[] }
  | { kind: 'chat'; chat_index: number });

// ── Custos (visão agregada de uso/gasto por conta) ──────────────────────────
export interface CostBucket {
  key: string;
  sessions: number;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  cost: number;
}

// ── Custos v2 (dashboard multi-agente: Claude Code + Codex + Pi) ────────────
// Um corte qualquer (dia, provedor, fonte, projeto, modelo). `key` é o valor da dimensão.
// O custo vem quebrado por tipo DENTRO do corte: é o que faz a barra do projeto mostrar a FORMA
// do gasto (projeto de output != projeto de cache) sem precisar clicar.
export interface DimBucket {
  key: string;
  // Rótulo legível quando a `key` não serve pra ler — hoje só a conta Anthropic, cuja chave é
  // 'anthropic:<uuid>' (identidade que não colide na malha) mas cujo nome é o e-mail. A tela
  // exibe `label ?? key`; ausente é o caso normal, em que a chave já é o nome.
  label?: string | null;
  sessions: number;
  // Quantas das `sessions` são transcript de subagente. Só o cubo do cliente preenche: o
  // servidor soma os `by_*` antes de mandar e lá os dois lados já estão misturados.
  subagentes?: number;
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
  cost: number;
  cost_input: number;
  cost_output: number;
  cost_cache_write: number;
  cost_cache_read: number;
  // Os três abaixo são opcionais porque servidor antigo da malha não manda: leia com `?? 0`.
  // Parte do cache_write gravada com validade de 1 h (custa 2× a entrada; a de 5 min, 1,25×).
  cache_write_1h?: number;
  // cache_write de respostas que PERDERAM o cache (expirou ou o contexto mudou) — fora a primeira
  // resposta do transcript e a logo depois de uma compactação, que gravariam de qualquer jeito.
  regravado?: number;
  // O que esses tokens custaram A MAIS do que se tivessem sido lidos do cache.
  custo_regravado?: number;
  // Tokens de custo conhecido e igual a zero: distingue o grátis do que está sem preço.
  free_tokens?: number;
}

// Uma linha por combinação que REALMENTE aconteceu (dia × provedor × fonte × projeto × modelo ×
// subagente). É o que os `by_*` perdem ao somar: depois de somado não dá pra separar "quanto
// daquele projeto foi de tal fonte". Esparso na prática — o número de combinações que existem é
// uma fração ínfima do produto das dimensões.
export interface ComboRow {
  dia: string;
  provider: string;
  source: string;
  project: string;
  model: string;
  subagente: boolean;
  sessions: number;
  // A mesma sessão pode contribuir em dias e modelos diferentes.
  session_ids?: string[];
  custo_sem_cache?: number;
  equivalente_cobrado?: number;
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
  cost: number;
  cost_input: number;
  cost_output: number;
  cost_cache_write: number;
  cost_cache_read: number;
  cache_write_1h?: number;
  regravado?: number;
  custo_regravado?: number;
  free_tokens?: number;
}

// A MESMA linha, depois de carimbada com a máquina de onde veio. O carimbo é do CLIENTE: nenhum
// backend manda este campo — `mergeReports` o escreve na hora de juntar as máquinas, porque
// depois de somado não dá pra separar "quanto disso foi da VPS". Mantido FORA do `ComboRow` de
// propósito: aquele é o formato do fio, e pôr nele um campo que servidor nenhum manda apagaria a
// fronteira que o resto deste módulo se esforça pra manter.
export interface ComboLocal extends ComboRow {
  servidor: string;
}

// Uma sessão do período, com os transcripts de subagente somados na conversa que os disparou. O
// servidor manda só as 100 mais caras dele; `model` é o id canônico do modelo que mais custou.
export interface SessaoCusto {
  session_id: string;
  source: string;
  provider: string;
  project: string;
  model: string;
  inicio: string; // YYYY-MM-DD
  fim: string;    // YYYY-MM-DD
  subagentes: number;
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
  cost: number;
  // Ausentes em servidor antigo.
  cost_input?: number;
  cost_output?: number;
  cost_cache_write?: number;
  cost_cache_read?: number;
  custo_regravado: number;
  free_tokens?: number;
}

// Limite semanal (`/api/costs/week`): o uso de cada conta desde a renovação, somado entre as máquinas do dono.
export interface CostsWeekSpent {
  input: number;
  output: number;
  cache_write: number;
  cache_read: number;
  cost_input: number;
  cost_output: number;
  cost_cache_write: number;
  cost_cache_read: number;
  // Tokens de modelos sem preço na tabela; ausente em servidor antigo.
  unpriced?: number;
  // Sessões e subagentes distintos; só no bloco "comparar".
  sessions?: number;
  subagents?: number;
}

/** Uma semana anterior até o mesmo ponto da atual; a % só existe quando a leitura foi guardada. */
export interface CostsWeekPast {
  inicio_ts: number;
  ate_ts: number;
  uso: CostsWeekSpent;
  history?: [number, number][];
  pct: number | null;
}

export interface CostsWeekCompare {
  atual: CostsWeekSpent;
  // Da mais recente (semana passada) para a mais antiga.
  semanas: CostsWeekPast[];
}

/** Uma semana do modo "limite das contas": da renovação até bater 100% (ou até o fim dela, ou agora). */
export interface CostsWeekLimit {
  inicio_ts: number;
  ate_ts: number;
  bateu_ts: number | null;
  // Desconhecida quando a semana é de antes do histórico guardado.
  pct: number | null;
  uso: CostsWeekSpent;
}

export interface CostsWeekAccount {
  id: string;
  label: string;
  provedor: string;
  pct: number;
  reset_ts: number;
  inicio_ts: number;
  lido_ts: number | null;
  // Leituras da cota ao longo da semana, [ts, pct]; ausente em servidor antigo.
  history?: [number, number][];
  // Cota zerada no meio da semana (reset dado), [ts, % de antes, % na primeira leitura depois]; ausente em servidor antigo.
  resets?: [number, number, number][];
  uso: CostsWeekSpent;
  // Ausente em servidor antigo.
  comparar?: CostsWeekCompare;
  // A semana atual e as anteriores, cada uma até bater 100%; ausente em servidor antigo.
  limite?: CostsWeekLimit[];
}

export interface CostsWeekMachine {
  id: string;
  estado: 'ok' | 'fora' | 'sem_versao' | 'aquecendo' | 'falhou';
  local?: boolean;
  // Rótulo das contas que ela não conseguiu ler; as outras entraram na soma.
  contas_fora?: string[];
}

export interface CostsWeek {
  contas: CostsWeekAccount[];
  // Contas da máquina que respondeu fora da soma, com o motivo.
  contas_fora?: { id: string; label: string; provedor: string; motivo: 'login_ilegivel' }[];
  maquinas: CostsWeekMachine[];
  usd_brl: number | null;
  // Máquinas somadas no limite mas fora da comparação, por versão antiga.
  comparar_fora?: string[];
}

// Mesmo carimbo de máquina do ComboLocal, pelo mesmo motivo.
export interface SessaoLocal extends SessaoCusto {
  servidor: string;
}

export interface KindBucket {
  kind: string; // "input" | "output" | "cache_write" | "cache_read"
  tokens: number;
  cost: number;
}

export interface RateInfo {
  model: string;
  provider: string;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  origin: string; // "override" | "models.dev" | "snapshot"
  cache_estimado?: boolean;
}

// Eco dos filtros que o servidor REALMENTE aplicou. FastAPI ignora query param desconhecido: um
// backend antigo recebe ?period=7d e devolve TUDO. Sem este eco o front somaria "7 dias da
// máquina A" com "sempre da máquina B" e mostraria como um período só.
export interface Applied {
  period: string;
  // Só no período "desde a renovação": o instante (segundos) e a conta pedidos, ecoados pelo servidor.
  inicio?: number;
  identidade?: string;
}

// O período "desde a renovação" de uma conta do limite semanal; cada máquina traduz a conta para as pastas dela.
export interface Renovacao {
  inicio: number;
  identidade: string;
}

export const PERIODO_RENOVACAO = 'renovacao';

// A resposta é deste pedido: período e, na renovação, instante e conta. Servidor antigo ecoa outro período.
export function aplicadoConfere(applied: Applied | null | undefined, period: string, renovacao: Renovacao | null = null): boolean {
  if (applied?.period !== period) return false;
  return !renovacao || (applied.inicio === renovacao.inicio && applied.identidade === renovacao.identidade);
}

// Formato COMPLETO — o que mergeReports produz e a tela consome. A tolerância a servidor antigo
// mora na ENTRADA (ServerResult usa Partial<CostReport>), não aqui: deixar tudo opcional nos dois
// lados obrigaria a tela inteira a `?? 0` num dado que o merge garante existir.
export interface CostReport {
  totals: DimBucket;
  by_day: DimBucket[];
  by_provider: DimBucket[];
  by_source: DimBucket[];
  by_project: DimBucket[];
  by_model: DimBucket[];
  by_kind: KindBucket[];
  rates: RateInfo[];
  sem_tarifa: string[];
  // Quanto custaria se NENHUM token fosse cache (cache W e R a preço de input cheio).
  custo_sem_cache: number;
  // Tokens em "equivalente-input": cada tipo pesado pela PRÓPRIA tarifa. Vem do servidor porque
  // depende da tarifa de cada modelo, que o front não tem.
  equivalente_cobrado: number;
  // Totais da janela imediatamente ANTERIOR, do mesmo tamanho — a régua do "subiu ou desceu".
  // null quando não dá pra comparar (period=all, ou janela anterior com pouco registro).
  anterior: DimBucket | null;
  // Detalhamento cruzado. OPCIONAL porque servidor da malha em versão antiga não manda: sem ele a
  // tela cai no recorte de uma dimensão só, a partir dos `by_*`.
  combos?: ComboRow[];
  // Sessões mais caras do período. Opcional pelo mesmo motivo do `combos`.
  sessoes?: SessaoCusto[];
  applied: Applied;
  usd_brl: number | null;
}

export interface Runner {
  label: string;
  command: string;
  source: 'npm' | 'make' | 'stack' | 'custom';
  is_dev_guess: boolean;
}

export interface RunInfo {
  command: string;
  since?: number | null;
}

export interface RunnersResponse {
  detected: Runner[];
  // Ausente num servidor mais antigo: a seção some, em vez de a tela quebrar.
  custom?: Runner[];
  remembered: string | null;
  running: RunInfo | null;
}

// Janela de rate-limit normalizada (GET /limits, Task B) — so Codex; ver docs/codex-app-server-contract.md.
export interface RateLimitWindow {
  usedPercent: number | null;
  windowMins: number | null;
  resetsAt: number | null; // epoch em SEGUNDOS
}

export interface SessionLimits {
  primary: RateLimitWindow | null;
  secondary: RateLimitWindow | null;
  planType: string | null;
}

// Modelo + reasoning effort do Codex (GET /models, Task C) — normalizado no backend a partir de
// `model/list` (hidden ja filtrado). effort e string livre (o que vier de supportedReasoningEfforts).
export interface CodexModelEffort {
  value: string;
  description: string | null;
}

export interface CodexModel {
  model: string;
  displayName: string | null;
  description: string | null;
  efforts: CodexModelEffort[];
  defaultEffort: string | null;
  serviceTiers?: { id: string; hidden?: boolean }[];
}

export interface CodexModelChoice {
  model: string | null;
  effort: string | null;
  mode?: 'default' | 'plan' | null;
  service_tier?: string | null;
}

export interface CodexModelsResponse {
  models: CodexModel[];
  current: CodexModelChoice;
}

// Modelo + nivel de raciocinio de uma sessao Pi (GET /pi/models). Vem do sidecar que a extensao
// hangar-state.ts publica perguntando pro proprio Pi — nao ha picker raspado aqui (o /model do Pi e
// uma lista com busca de ~300 modelos). `levels` sao os niveis que o modelo ATUAL aceita: variam
// por modelo (medido: glm-5.2 -> off/low/medium/high/xhigh; k3 -> low/high/max).
export interface PiModel {
  provider: string;
  id: string;
  name: string;
  reasoning: boolean;
  // Vêm do `pi --list-models` (fonte da lista). O sidecar não publica os dois, então são opcionais:
  // etiqueta que a fonte não informar simplesmente não aparece.
  context?: string;
  images?: boolean;
}

export interface PiModelsResponse {
  models: PiModel[];
  current: { provider: string; id: string; name?: string } | null;
  thinking: string | null;
  levels: string[];
}

// Um anexo já enviado pra sessão (GET /api/sessions/{name}/uploads) — a galeria lista a pasta
// daquela sessão no cofre. expires_in_days vem do backend (só ele conhece o prazo de retenção);
// null = retenção desligada e PODE ser <= 0: o prune só roda no próximo upload, então um anexo
// vencido continua aparecendo até lá.
export interface UploadFile {
  filename: string;
  size: number;
  mtime: number;            // epoch em SEGUNDOS
  expires_in_days: number | null;
}

// Arvore de arquivos do repo da sessao (GET /api/sessions/{name}/files/list).
// `changed` e a 1a letra do XY do porcelain (git_ops.changed_files, com strip): o backend
// devolve M/A/D/R/C/U/T/? de verdade — rename, copy, merge e troca de tipo tambem aparecem.
export interface TreeEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  changed: 'M' | 'A' | 'D' | 'R' | 'C' | 'U' | 'T' | '?' | null;
  add: number;
  del: number;
}

export interface TreeListing { entries: TreeEntry[]; truncated: boolean }

// Conteudo de UM arquivo (GET /api/sessions/{name}/files/read). `truncated` no teto de 512 KB.
// `digest` é a impressão do que foi lido; volta pro backend ao salvar, que recusa a gravação se
// o arquivo mudou no disco no meio (o agente da sessão edita os mesmos arquivos). É `null` numa
// leitura truncada — e sem digest não há gravação.
export interface FileContent { path: string; text: string; size: number; truncated: boolean; digest: string | null }

// Um achado da busca (GET /api/sessions/{name}/files/search). No modo `names`, line e text vem null.
export interface FileSearchHit { path: string; line: number | null; text: string | null }

export interface SearchResult { hits: FileSearchHit[]; truncated: boolean; mode: 'names' | 'contents' }

// Diff de UM arquivo (POST /api/sessions/{name}/git/path-diff). `escopo_usado` pode divergir do
// pedido: `branch` cai pra `nao_commitado` quando a base nao da pra achar (base/motivo dizem o porque).
// `motivo` e um CODIGO (chave `arq_*`) que o front traduz via errosApi — nunca frase; codigo
// desconhecido simplesmente nao desenha (FileViewer).
export interface PathDiff {
  path: string;
  diff: string;
  truncated: boolean;
  escopo_pedido: 'branch' | 'nao_commitado';
  escopo_usado: 'branch' | 'nao_commitado';
  base: string | null;
  motivo: string | null;
  // Texto do arquivo na base — o lado esquerdo do diff, pro visor desenhá-lo dentro do editor.
  // `""` = arquivo novo (tudo é adição); `null` = não há versão na base ou o arquivo é grande demais.
  original: string | null;
}

// ── Orquestração (GET /api/orq, /api/orq/{id}) ────────────────────────
// Espelha o que `crates/hangar-server/src/orchestration/` responde. `eventos`/`eventos_execucao` só vêm no DETALHE —
// a lista os corta pra não trafegar a linha do tempo inteira de toda execução.
export interface OrqEvento {
  ts: string;
  tipo: 'execucao_inicio' | 'task_inicio' | 'entrega' | 'veredito' | 'sessao_trocada' | 'execucao_fim';
  task?: number;
  rodada?: number;
  resultado?: string;
  sessao?: string;
  commit?: string;
  motivo?: string;
  de?: string;
  para?: string;
  titulo?: string;
  executor?: string;
  par?: string;
  ts_aproximado?: boolean;
}

export interface OrqTask {
  task: number;
  titulo: string;
  executor: string;
  par: string;
  rodadas: number;      // 0 = desconhecido (o arquivo omitiu a rodada), nunca "de primeira"
  resultado: string | null;
  inicio: string | null;
  fim: string | null;
  eventos?: OrqEvento[];
}

export interface OrqRunMetadata {
  title: string;
  plan: string;
  repo: string;
  total_tasks: number | null;
  error: string | null;
}

export interface OrqExecucao {
  id: string;
  plano: string;
  metadata?: OrqRunMetadata;
  branch: string;
  gid: string;
  inicio: string | null;
  fim: string | null;          // null = execução viva
  resultado: string | null;
  tasks: OrqTask[];
  eventos_execucao?: OrqEvento[];
  voltas: number;
  aprovadas_primeira: number;
  reconstruida: boolean;
  watchdog?: OrqWatchdog;      // só na LISTA: o chip do condutor no card
}

export interface OrqFicha {
  par: string;
  aceitas: number;
  nao_aceitas: number;
  aprovadas_primeira: number;
  rodadas_media: number;
}

// ── Condutor (GET /api/orq/{id}/conductor) — espelha backend/app/orq_conductor.py ──────
export interface OrqWatchdog {
  alive: boolean;
  last_cycle: string | null;   // ts do último batimento (vigia.json)
  since: string | null;        // unidade no ar desde (systemd)
  restarts: number | null;
  unit: string | null;
  unit_state: string | null;
  arbiter: string | null;
  watching: string[];
  source: 'heartbeat' | 'systemd' | 'none' | 'unavailable';
}

export type OrqFeedKind = 'woke' | 'dropped' | 'notice' | 'alarm' | 'event';

export interface OrqJev {
  mode: string | null;
  choice: string | null;
  p: number | null;
  probs?: Record<string, number | null>;
  veto: Record<string, number | null>;
  held: string[];              // vetos acima do limiar: os que mantiveram o árbitro acordado
  would_drop: boolean | null;
  error: string | null;
}

export interface OrqFeedItem {
  id: string;                  // estável entre revalidações: fonte + linha do arquivo
  ts: string;
  kind: OrqFeedKind;
  text: string;
  task: number | null;
  jev: OrqJev | null;
}

export interface OrqConductor {
  watchdog: OrqWatchdog;
  feed: OrqFeedItem[];
  truncated: boolean;
  skipped: number;
}

export type OrqEntryKind = 'advance' | 'woke' | 'would_drop' | 'dropped' | 'failed' | 'notice';

export type OrqLine =
  | { code: 'opened'; sessions: { name: string; provider: string; model: string }[] }
  | { code: 'integrated'; merge: boolean }
  | { code: 'delivered'; round: number; commit: string | null }
  | { code: 'red_back'; executor: string }
  | { code: 'red_retry' };

export interface OrqDecidedBy {
  source: 'rule' | 'alarm' | 'jev' | 'regex';
  rule: 'mark' | 'orchestrator' | null;
  jev: OrqJev | null;
  regex: { verdict: 'drop' | 'wake'; category: string | null } | null;
  regex_agreed: boolean | null;
}

export interface OrqEntry {
  kind: OrqEntryKind;
  task: number | null;
  line: OrqLine | null;
  origin: 'notify' | 'orchestrator' | null;
  sender: string | null;
  mark: 'decisao' | null;
  alarm: boolean;
  rejected_round: number | null;
  body: string;
  question: string | null;
  parecer: string | null;
  error: string | null;
  decided_by: OrqDecidedBy | null;
}

export type OrqTaskState =
  | 'queued' | 'executing' | 'in_review' | 'rejected' | 'approved' | 'integrated' | 'integration_red';

export interface OrqTiming {
  started_at: string | null;
  finished_at: string | null;
  elapsed_seconds: number | null;
}

export interface OrqPanelTask {
  n: number;
  title: string;
  state: OrqTaskState;
  round: number | null;
  timing?: OrqTiming;
}

export interface OrqTeamMember {
  name: string;
  role: 'arbiter' | 'executor' | 'reviewer';
  task: number | null;
  current: boolean;
  last: {
    code: 'started' | 'delivered' | 'approved' | 'rejected' | 'swapped_in';
    round: number | null;
    ts: string;
  } | null;
}

export interface OrqDecision {
  task: number | null;
  ts: string;
  question: string;
  parecer: string | null;
  event_id: string;
}

export interface OrqAutomation {
  mode: { jev: string; regex: string }; // "on" | "shadow" | "off"
  woke: { total: number; decisions: number; alarms: number; messages: number };
  alone: { total: number; opened: number; integrated: number; dropped: number };
  dropped_by_jev: number;
  advanced: {
    would_drop: number;
    disagree: number;
    judged: number;
    min_confidence: { p: number; choice: string; ts: string; text: string } | null;
    by_rule: number;
  };
}

export interface OrqConsumptionModel {
  model: string;
  sessions: number;
  new: number;
  cache_read: number;
  usd: number | null;
}

export interface OrqConsumption {
  computed_at: string;
  since: string | null;
  until?: string | null;
  sessions: { team: number; measured: number; missing: string[] };
  totals: { new: number; cache_read: number; usd: number | null; usd_partial: boolean };
  providers: {
    provider: string;
    sessions: number;
    new: number;
    cache_read: number;
    usd: number | null;
    models: OrqConsumptionModel[];
  }[];
  missing_prices: string[];
  subagents: boolean;
}

export interface OrqIntegration {
  branch: string | null;
  last: { task: number; commit: string; ts: string } | null;
  outcome: 'green' | 'red' | 'conflict' | 'failed' | null;
  red_log: string | null;
  delivery_checks: { ok: number; total: number; failing: number[] };
}

export interface OrqPanel {
  run: string;
  metadata?: OrqRunMetadata;
  gid: string;
  errors: { file: string; error: string }[];
  empty: boolean;
  timing?: OrqTiming;
  tasks: { integrated: number; total: number; total_known: boolean; rows: OrqPanelTask[] };
  team: OrqTeamMember[];
  decisions: OrqDecision[];
  automation: OrqAutomation;
  consumption: OrqConsumption | null;
  integration: OrqIntegration;
}

export interface OrqLista {
  execucoes: OrqExecucao[];
  fichas: OrqFicha[];
}

// ── Botão Atualizar ────────────────────────────────────────────────────────────────────────────

export interface AtualizacaoMudanca {
  sha: string;
  titulo: string;
}

export interface AtualizacaoPasso {
  id: string;
  titulo: string;
  texto: string;
}

/** O que o motor está fazendo agora. Vem do arquivo de estado, que sobrevive ao restart. */
export interface AtualizacaoEstado {
  fase?: 'rodando' | 'pronto';
  /** PID do motor de atualização/reinício; no Windows pode diferir do lançador do POST. */
  pid?: number;
  /** Identifica o reinício mesmo quando o lançador do Python abre outro processo. */
  request_id?: string | null;
  etapa?: string;
  passo?: number;
  total?: number;
  texto?: string;
  ok?: boolean | null;
  erro?: string;
  resgate?: string | null;
  /** O código anterior foi restaurado no disco. */
  voltou?: boolean;
  /** O servidor respondeu depois disso. Separado de `voltou`: reverter e não subir é um terceiro caso. */
  no_ar?: boolean;
  reiniciar_manual?: boolean;
  /** O último reinício pedido pela tela falhou. Escrito pelo processo destacado, único canal dele. */
  reinicio_erro?: string | null;
  /** Relatório automático da falha: `pendente` enquanto sai, depois o código do worker. */
  relatorio?: string;
  /** Código do erro quando o relatório automático não saiu. */
  relatorio_erro?: string;
  /** Arquivos de `docs/atualizacoes/` que o app ignorou por estarem malformados. */
  passos_invalidos?: string[];
  /** Comandos e saída, pra tela poder mostrar o que está rodando agora. */
  log?: string[];
  /** Quando a etapa atual começou — a tela conta daqui pra mostrar que não travou. */
  etapa_inicio?: string;
  /** Terminou bem, mas algo ficou pra trás (ex: dependências da janela nativa). */
  avisos?: string[];
  /** O pull tocou `shell/`: a janela nativa só pega o código novo ao fechar e abrir o app. */
  shell_mudou?: boolean;
  commit_de?: string;
  commit_para?: string;
  /** Só servidor antigo manda: build pendente no CI não é estado de atualização, e os clientes ignoram. */
  waiting_for_server_build?: boolean;
  ts?: string;
}

export interface AtualizacaoPreVoo {
  pode: boolean;
  faltando: string[];
  branch?: string;
  /** Branch que o Atualizar segue (`CP_UPDATE_BRANCH`, ou main). Ausente em servidor antigo. */
  alvo?: string;
  sujo?: number;
  ahead?: number;
  behind?: number;
  divergiu?: boolean;
  topologia?: 'systemd' | 'windows' | 'manual';
  /** Checkout fora de main/master: atualizar arrastaria a branch de trabalho, então o backend recusa. */
  branch_de_trabalho?: boolean;
}

export interface Atualizacao {
  /** `repo` é o disco; `backend` é o processo vivo. Divergem durante a atualização — é o ponto. */
  versoes: { repo: string; backend: string };
  /** `2026.09.14-ae8a7bf`: data do commit + hash. `remoto` é o origin/main do último fetch.
   *  Ausente em servidor anterior a este campo. */
  versao_legivel?: { repo: string | null; backend: string | null; remoto: string | null };
  /** Commits em origin/main que ainda não estão aqui. */
  atras?: number;
  atualizacao_disponivel: boolean;
  /** Aviso importante ainda não aceito: oferece o Atualizar mesmo sem versão nova. */
  pending_warning?: boolean;
  /** API de cliente do servidor publicado para esta máquina; ausente em servidor anterior = 1. */
  api_publicado?: number;
  mudancas: AtualizacaoMudanca[];
  passos: AtualizacaoPasso[];
  pre_voo: AtualizacaoPreVoo;
  estado: AtualizacaoEstado;
}

/** `GET /api/update/notes`: o que a próxima atualização traz, lido antes de atualizar. */
export type UpdateMode = 'package' | 'developer';
/** `choice: 'mode'` = o aviso da migração, que pede o modo; `mode` é o atual (`null` = não migrou). */
export interface UpdateWarning { id: string; title: string; text: string; choice?: 'mode'; mode?: UpdateMode | null }
export type UpdateNewsKind = 'new' | 'improvement' | 'fix';
export type UpdateNewsPlatforms = 'desktop' | 'mobile' | 'all';
export interface UpdateNews {
  id: string;
  title: string;
  kind: UpdateNewsKind;
  text: string;
  platforms: UpdateNewsPlatforms;
  try_it: string | null;
  animation: string | null;
  /** Vídeo do cartão: o servidor só manda com os quatro campos e os arquivos em https://hangar.dev.br/. */
  video?: UpdateNewsVideo;
  /** Nível mínimo de `NEWS_APP_LEVEL` que o cartão pede. */
  app?: number;
}
export interface UpdateNewsVideo {
  /** MP4 com som, que abre no player. */
  url: string;
  /** Trecho curto sem som que toca em laço no cartão. */
  preview: string;
  /** Imagem parada: fundo da prévia e o cartão com "reduzir movimento". */
  poster: string;
  /** Como a pílula mostra, `1:23`. */
  duration: string;
}
/** Item do histórico de novidades (`GET /api/news`); `summary` é o 1º parágrafo de `text`. */
export interface NewsHistoryItem extends UpdateNews {
  date: string;
  summary: string;
  more: boolean;
  anchor?: string;
  /** Id do artigo do manual ligado a esta novidade. */
  manual?: string;
}
export interface NewsHistory { news: NewsHistoryItem[] }
export interface ManualSection { id: string; title: string; markdown: string }
export interface ManualArticle {
  id: string;
  title: string;
  summary: string;
  /** Nome do ícone Lucide. */
  icon: string | null;
  platforms: UpdateNewsPlatforms;
  anchor?: string;
  intro: string;
  sections: ManualSection[];
  news: { id: string; date: string; title: string; platforms: UpdateNewsPlatforms }[];
}
export type ManualCategoryId = 'comecar' | 'sessoes' | 'ferramentas' | 'problemas';
export interface ManualCategory { id: ManualCategoryId; articles: ManualArticle[] }
export interface Manual { categories: ManualCategory[] }
/** `incomplete`: o servidor não leu os avisos da versão nova (só o da migração, que é local). */
export interface UpdateNotes { target: string; warnings: UpdateWarning[]; news: UpdateNews[]; incomplete?: boolean }
