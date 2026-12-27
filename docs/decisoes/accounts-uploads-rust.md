# Contas e anexos no servidor Rust

A migração cobre as contas Claude/Codex e os anexos de sessão. Outros módulos do
backend continuam no Python. O protocolo interno muda nos dois lados juntos.

## Contas

O catálogo, a criação, o preparo, o login, o estado, o cancelamento e o logout são
decididos pelo Rust. Os auxiliares nativos usam a CLI do provedor e a proteção por
conta. A ponte fornece fatos de uso; as janelas do login e da renovação do Claude
são do Rust (`accounts/claude_window.rs`).
Os destinos secundários Pi/omp são escritos diretamente pelo Rust.

O cache de cotas continua no formato existente, com um escritor e publicação
atômica. O TTL é de cinco minutos; um 429 espera dez minutos, inclusive após
reinício e pedido forçado. O último resultado legível é conservado quando a rede
falha. A assinatura da credencial impede reutilizar a leitura de uma identidade
anterior. Provedores fora desta migração continuam fornecendo leituras pelo Python.

A renovação Claude verifica o uso da conta e mantém exclusividade durante a CLI.
Uma resposta perdida ao abrir ou fechar a janela conserva a guarda e o registro
da operação para limpeza. Uma operação encerrada não pode abrir uma janela tardia.
Não há laço de renovação no Python: sem o Rust, nenhuma conta é renovada.

A redefinição Codex relê a janela de sete dias e só consome crédito quando ela está
em 100%. O UUID é gravado antes do consumo. Retentativas usam a mesma chave; um
resultado definitivo fica persistido e não dispara outro consumo. Depois do
resultado, o cache é invalidado e os limites são relidos.

Apagar uma conta Claude ou Codex copia antes as conversas dela para a conta padrão
do mesmo provedor (`projects/` do Claude; `sessions/` e `archived_sessions/` do
Codex), no mesmo caminho relativo e sem sobrescrever: arquivo igual é pulado e
arquivo diferente vira `<nome>.from-<conta><ext>`. Essa cópia não é conversa: só
`<uuid>.jsonl` conta como transcript (`archive.conversation_files` no Python,
`is_conversation_file` no Rust), em Arquivo, retomada, índice, contagem de worktree e
escolha do transcript da sessão pelo mtime. Link, socket ou fifo entre as conversas,
inclusive a própria raiz (`projects/`, `sessions/`), recusa a exclusão: seguir levaria o que mora fora da conta, pular o apagaria calado. A exceção é o link que aponta para dentro da conta padrão ou, no Claude, do `~/.claude` real (o `memory/` de cada projeto aponta para lá mesmo com `CLAUDE_CONFIG_DIR`): não guarda nada da conta, é pulado e sai com ela. Link quebrado vale pelo alvo escrito nele. A cópia mantém o modo do arquivo (0600 no Claude) e pasta
nova nasce 0700. Só depois da cópia e de cada pasta criada gravadas no disco a pasta
é removida; falha na cópia recusa a exclusão com
`account_transcripts_merge_failed` e mantém a conta. `keep_transcripts=0` volta a
apagar tudo; ausente vale guardar, para cliente antigo não perder conversa.

### Matar o Claude no meio da renovação apaga o login (15/12/2026)

Queda real numa máquina Windows: token de acesso a ~65 s do vencimento, três Claude subindo na mesma conta e um
auxiliar morto pelo prazo; o servidor revogou o token antigo (401 "revoked"), o novo nunca chegou ao
`.credentials.json` e o CLI apagou a credencial.

Reprodução numa VM Windows com Claude Code 2.1.347, `expiresAt` encurtado para 2 min:

- A trava de renovação é a pasta `.oauth_refresh.lock` na pasta da conta, com `.oauth_refresh.lock.owner` em
  JSON (`pid`, `procStart`, `parentPid`). Aparece ~210-310 ms depois da partida e some no instante em que o
  token novo é gravado, ~400-600 ms depois. `claude mcp list` pega a mesma trava.
- Três `claude -p` juntos (comuns ou com o ambiente dos auxiliares), nada morto: uma renovação, login vivo.
- Um de dois `claude -p` morto à força depois de a trava sumir: login vivo nas 5 repetições.
- Morto à força 100 ms ou 500 ms depois de a trava aparecer: o outro esperou a trava largada ~8 s, recebeu
  "OAuth session expired and could not be refreshed" e o CLI apagou a credencial. Morto aos 300 ms do início,
  antes do pedido ao servidor: login vivo.

No Windows todo término do Hangar é à força (`TerminateJobObject`, `taskkill /F`), por isso a queda aparecia
lá. Correção: `hangar-claude-p/src/refresh_guard.rs` espera a trava antes de qualquer término de Claude (regra em
harnesses.md). Corrida que fica: o Claude pega a trava entre a espera e o término (milissegundos).

### Catálogo de modelos renovava o token e apagava o login (16/12/2026)

Notebook Linux, Claude Code 2.1.348, conta padrão `~/.claude` sem sessão aberta. Às 06:22:06 o
`.credentials.json` foi regravado com `accessToken`, `refreshToken` e `expiresAt` vazios e o
`refreshTokenExpiresAt` ainda em 10/01/2027: recusa da renovação, não prazo. No mesmo segundo nasceu um
`claude` com `entrypoint: sdk-cli` em `/tmp/.tmpUXkIFh` (`~/.claude/sessions/517087.json`), junto com a
abertura do app (`GET /api/placement/facts`, `/api/worktrees`). É o `claude -p` do catálogo de modelos
(`dictation/catalog.rs`, `list_models`), encerrado logo depois da resposta. Ele subia de novo a cada
abertura do app depois de 10 min sem uso (cache só em memória): 15 vezes na conta padrão entre 15/12 14:22 e
16/12 06:22, e 37 nas outras duas contas. As subidas de 22:47 e 00:23 rodaram antes da espera da trava
(PR #1025, instalada às 05:16). Provável: uma delas foi encerrada no meio da renovação, e a de 06:22 já
achou o token de renovação inválido (o arquivo anterior foi sobrescrito, sem prova direta).

Correção: com uma lista da conta já guardada, o catálogo não abre o Claude com o token a menos de 10 min
de vencer (folga maior que a do CLI para renovar ao subir); sem lista, abre como antes, porque transferência
de sessão, resumo e ditado dependem dele. A lista fica em disco sem prazo. A proteção não vale no macOS (o login
fica no chaveiro e o arquivo não diz o prazo) nem em conta com chave de API (`ANTHROPIC_API_KEY`,
`ANTHROPIC_AUTH_TOKEN` ou `apiKeyHelper`) ou nuvem (`CLAUDE_CODE_USE_*`), que não depende do token. A lista guardada só serve à mesma conta
(`accountUuid` de `.claude.json`), e as listas do Claude ficam fora do limite de 64 entradas do cache. A identidade de `.credentials.json` passa a ser só
`claudeAiOauth` sem os tokens: o CLI regrava `mcpOAuth` no mesmo arquivo, e isso apagava o cache.

### Renovação do Claude só na margem do CLI (02/12/2026)

Medido no binário do Claude Code 2.1.334: o CLI só renova o `accessToken` quando faltam 5 minutos
ou menos. O laço abria a janela com até 90 minutos restantes e esperava 45 s por uma troca que o CLI
recusa (telemetria de 7 dias, pacotes 0.1.0.12800 a 0.1.0.12922: `timeout` 15 vezes em 7 máquinas).
Agora ele age com 4 minutos ou menos e acorda quando a conta mais próxima entra nessa margem, entre
60 s e 6 h. Falha de renovação espera 30 min, 1 h, 2 h e 6 h por credencial; conta em uso por uma
sessão espera sempre 30 min.

Sem `refreshToken`, ou com ele vencido, a conta se repetia a cada leitura de cota
(`login_needed_expired` 731 vezes em 3 máquinas; `login_needed_missing` 89 vezes em 12). O aviso sai
uma vez por credencial e o cache de cotas guarda `login_needed`, que segura a leitura automática,
inclusive após reinício, até o `.credentials.json` mudar ou a pessoa pedir Atualizar. Só o
`accessToken` vencido em disco estaciona: 401/403 com ele no prazo pode ser passageiro.

### Catálogo efetivo em crate próprio (29/11/2026)

`hangar-account-catalog` descobre contas, valida marcadores, resolve a identidade dos
caminhos, lê apelidos e a lista fixa Claude e protege as contas padrão/ativas contra
exclusão. Usa `hangar-core::account_env`; a validação comum de identificadores mora
em `hangar-core::ids::valid_config_name`. O servidor conserva os caminhos públicos
de `accounts::catalog`, `accounts::types` e `accounts::storage` por reexportação e
delegação. O catálogo consulta o ambiente emprestado a cada chamada, acompanhando
as alterações do `AccountService`. Autenticação, renovação, cotas, locks, preparo,
criação, exclusão e composição HTTP continuam no servidor.

### Sem reserva Python (09/10/2026)

Contas e cotas não têm mais reserva Python. No modo `python` (sem binário,
`CP_RUST_SERVER=0`, `--reload` ou supervisor que desistiu), as rotas de conta e cota
que o Rust atende respondem 503 com `accounts_need_rust_server`, e os consumidores
internos (criação de sessão, `loop.py`, política do runtime, catálogo de provedores)
tratam a ponte ausente como "sem cota, sem login conhecido", sem ler
credencial nem abrir CLI. O conserto de OAuth da saúde dos harnesses (importar e
espalhar o login do ChatGPT) também recusa com o mesmo código. Manter as duas implementações custava código duplicado e
testes que provavam um caminho que quase nunca roda. A lista de credenciais
(`GET /api/credenciais`) passou ao Rust em 13/10 e segue a mesma regra: no modo `python`
responde 503 `accounts_need_rust_server`.

Na migração inicial, ficaram no Python os caminhos que o Rust consumia ou ainda não atendia:

- os leitores de cota Codex que a transferência de conversa usa;
- as escritas de credenciais: apelido, sincronização nos agentes e
  remoção de provedor Kimi.

Desde 11/11/2026, `PUT /api/credenciais/cookie` grava e remove o cookie pelo crate
`hangar-opencode-cookie` e invalida somente a cota desse ID dentro do servidor. O arquivo
compartilhado continua privado desde sua criação, as escritas são serializadas e a falha de
persistência do cache de cotas não transforma um cookie salvo em falha. Os módulos Python e
seu roteador foram retirados, sem ponte ou reserva.

Desde 13/10/2026 a lista `GET /api/credenciais` e as cotas de Kimi, CommandCode e OpenCode
são do Rust, sem pergunta ao Python (ver "Migrar é migrar o caminho inteiro" em
[plataforma.md](plataforma.md#migrar-é-migrar-o-caminho-inteiro)).

### Reconciliação das contas Claude no Rust (24/10/2026)

A manutenção do config dir de cada conta Claude do Hangar (atalhos para o `~/.claude`, cópia e
espelho do `settings.json` com `enabledPlugins` por plugin, espelho dos `mcpServers` do
`~/.claude.json`, atalho da memória de cada projeto, conferência de plugins, gaveta `.drift`,
semeadura do `.claude.json` sem `oauthAccount` na criação) é do Rust:
`crates/hangar-accounts-service/src/accounts/claude_config.rs`.

- A abertura de sessão (inclusive a reserva pré-aquecida e o `hangar-server open` com o servidor
  fora) reconcilia em processo sob a guarda da conta, com teto de 120 s que vale para as travas e
  impede a reconciliação de começar depois dele. A criação pelo app semeia em processo.
  O preparo Codex também passou ao Rust e a rota privada foi retirada (seção abaixo).
- O shell chega à mesma regra por `hangar-conta` (lançador Python que só chama `hangar-server
  conta`), com o contrato de sempre: caminho no stdout, avisos `hangar-conta: ` no stderr, saídas
  0/1/2/126. O conserto "Contas" da saúde e a criação pela sincronização entre máquinas chamam esse
  comando (`contas.reconciliar`/`contas.criar`).
- Travas: guarda da conta (`~/.hangar/account-locks`), `~/.hangar-contas.lock` e o marcador da
  conta (`.hangar-account-pending` na semeadura), nessa ordem, inclusive no Windows.
- Paridade provada contra o Python de origem (b2832ee04) rodando o `scripts/hangar-conta` antigo; o
  esperado medido fica em `crates/hangar-server/tests/it/accounts_reconcile_cases.rs`.
- Corrigido depois da paridade: `.claude.json.lock` e `mcp-needs-auth-cache.json` entram no
  runtime por conta (iam para a gaveta ou subiam para o `~/.claude`); a poda da gaveta nunca apaga
  a versão que acabou de guardar; erro de disco na criação Claude diz o motivo e o caminho (antes
  "operação de conta Codex recusada" ou "ocupada"); a gaveta copia quando o `rename` falha entre
  montagens, como o `shutil.move`.
- Desde 22/12/2026, fora da criação, o que não sincroniza vira aviso e o resto segue, com saída 0: a recusa
  total impedia abrir a sessão por um link. Seguem recusando pasta que não é conta, projeto inválido e trava presa.
- Diferenças aceitas: texto do erro do sistema dentro das mensagens (o caminho fica); falha
  inesperada vira erro com código em vez de traceback; trava da conta real no Windows; LF no
  Windows; avisos de memória em ordem de projeto; diário em `diario/hangar-conta/` (comando) e
  `diario/servidor-rust/` (servidor), gravado em lote; sem as etapas `conta.criar.etapa`; NaN,
  Infinity, inteiro além de 64 bits e caracteres U+10F800–U+10FFFF recusados ou alterados; junction
  do Windows tratada como atalho; conta do `--new` com pasta 0700; sem o binário `hangar-server`,
  `hangar-conta` sai 126.

### Preparação e invalidação Codex sem Python (12/11/2026)

O espelhamento da conta padrão nas adicionais pertence ao `hangar-codex-account-sync`, ligado
ao coordenador de preparação existente. Configuração, recursos e plugins conservam o manifesto
gerenciado, as alterações pessoais e a separação de identidade entre contas. O escritor TOML,
os processos administrativos e a leitura de confiança são os mesmos da integração Codex.

As rotas privadas `accounts/prepare`, `accounts/prepare/wait` e `accounts/codex-invalidate`
foram retiradas. Depois do login ou logout, a invalidação alcança diretamente o catálogo de
modelos compartilhado no Rust; não há volta ao Python. A guarda da conta dura até o fim das
operações nativas; uma operação interrompida não vira sucesso pela ausência de seu executor.

A assinatura interna do cache muda e provoca uma reconferência no primeiro uso. Essa diferença
foi aprovada; o manifesto e os arquivos pessoais permanecem. Os testes do novo crate cobrem o
espelhamento e suas fronteiras, e os testes de contas cobrem a coordenação e a invalidação.

Também foi aprovada a categoria técnica genérica em `params.error` quando a fronteira de
escrita de configuração ou adaptação de hooks não conserva a classe da exceção Python.
O código público que identifica o problema permanece igual.

A preparação conserva o manifesto dos efeitos já concluídos mesmo se uma etapa posterior
falhar; só a assinatura do cache depende da verificação final. Plugins retirados da fonte
permanecem gerenciados até confirmar sua ausência ou desativação. O filtro de ambiente ignora
diferenças de caixa e exclui tokens literais e cabeçalhos de autenticação dos provedores,
preservando referências a variáveis de ambiente. Caminhos de hooks com `./` são normalizados.
A confiança de projeto preenche a chave ausente sem substituir uma escolha explícita.

Restrições de login e workspace guardam separadamente a observação atual e os valores
efetivamente escritos pelo Hangar. Ao retirar um perfil da fonte, só estes últimos podem ser
removidos, e apenas se ainda forem iguais ao valor gravado. Alteração pessoal mantém o registro
pendente; manifesto antigo sem prova de posse nunca autoriza apagar ou sobrescrever a restrição.
Uma tentativa de escrita descartada também não transfere sua intenção para a tentativa seguinte.

## Anexos

O Rust atende upload, galeria, download e resolução de áudio pelo cofre existente.
O corpo entra em stream, com limite de 100 MiB (vídeo de sessão: 4 GiB, ver
[abaixo](#vídeo-grande-aceito-e-compactado-no-servidor-27122026)), temporário privado e publicação
sem sobrescrever um arquivo anterior. Desconexão remove somente o temporário
daquela operação. A galeria e a poda usam a mesma retenção configurada.

O download mantém o descritor validado durante a resposta, suporta Range/If-Range
e dispõe HTML em iframe isolado. SVG/XML mantêm o MIME do `mime_guess`
e bloqueiam scripts.

Vídeos geram seis quadros distribuídos pela duração e uma faixa de áudio.
Sem duração legível, é tentado um quadro inicial. Cada subprocesso tem prazo,
e os derivados só entram na galeria depois da publicação pelo cofre. Falha de
extração ou transcrição preserva o upload original. `audio_only` evita extração e
transcrição duplicadas.

Desde 18/10/2026 nenhum pedido de anexo pergunta ao Python. Antes, cada pedido buscava
`/internal/sessions/{nome}/uploads-facts` (pasta, id, retenção, MIME, trava da troca) e o vídeo
transcrevia por `/internal/.../upload-transcript`, que voltava ao Rust: uma volta Rust → Python
→ Rust que prendia uma thread do Python. Agora a sessão e o `cwd` vêm da descoberta da lista
(`side.locate`), o id é o `session_key` do transcript (o nome enquanto não há transcript), a
retenção é a do `runtime-config.json`, depois `CP_UPLOAD_RETENTION_DAYS`, depois 30, e a
transcrição do vídeo roda no serviço de transcrição, no perfil de vídeo. O `/transcribe` da
sessão também é do Rust: grava ou resolve o áudio no cofre, transcreve e organiza dentro do
processo; o corte de 180/270 s da ponte Python deixou de existir, vale o prazo do serviço.

Connect (8768) e convidado com login entram pelo Python, que autentica e repassa em fluxo
(`account_bridge.forward_stream`) a `/__hangar_server/forwarded`; `x-hangar-forwarded-guest: 1`
mantém os limites do convidado (sem caminho absoluto no `/transcribe`, sem a conta do harness
na organização). No modo `python` do Supervisor essas rotas respondem 503
`erro_midia_precisa_rust`, sem reserva Python.

## Vídeo grande: aceito e compactado no servidor (27/12/2026)

O dono anexou pelo iPhone uma gravação de tela de 1 GB e levou `413: arquivo maior que 100 MiB`.

- **Teto pelo nome do arquivo.** Vídeo (`media::is_video`) em `POST /api/sessions/{nome}/upload` vai até 4 GiB
  (`store::MAX_VIDEO_BYTES`); o resto, o Assistente, o ditado e todo convidado seguem em 100 MiB. Acima
  dos 4 GiB o código é `erro_video_grande`.
- **Compactação depois da mensagem.** Vídeo acima de 100 MiB em `mp4`, `mov` ou `m4v` vira H.264 1080p a até 30 quadros,
  em segundo plano, depois de quadros e fala: a mensagem não espera. Uma por vez e com duas threads. O caminho não muda,
  porque a mensagem já o cita; a troca é atômica, e quem está lendo termina de ler o antigo. A data
  do arquivo continua a do envio: a retenção, a galeria e a janela de 10 min do anexo mandado antes da conversa (`Fallback`) saem dela.
- **Na dúvida fica o original:** erro de decodificação, imagem com duração diferente ou ilegível, ganho menor que 10%, arquivo
  editado no meio, pouco espaço em disco (conferido só no Linux) ou `ffmpeg` ausente. A falha vai ao diário
  (`rust.uploads_failed`, `upload_compact_*`).
- **Espaço em disco.** Vídeo que deixaria menos de 1 GiB livre é recusado antes de gravar (`erro_disco_sem_espaco`, só no Linux).
- **Som.** Vão todas as faixas, menos a do Áudio Espacial do iPhone (`apac`), que o `ffmpeg` não lê e repete a faixa comum. Outra
  faixa ilegível mantém o original.
- **Nada de cópia na pasta temporária.** O `extract` copiava o vídeo para o `/tmp`, que em várias máquinas fica na RAM:
  com 4 GiB acabaria com ela. Agora o `ffmpeg` lê do cofre, e a compactação trabalha em `~/.hangar/uploads-compact`,
  esvaziada na compactação seguinte. O temporário de um envio cortado pela queda do servidor sai com a poda.
- **Por que não no iPhone.** O `videoExportPreset` do `expo-image-picker` compacta na escolha, mas em todo vídeo, inclusive
  o pequeno, sem mostrar progresso, só no iOS, e sem garantir que o resultado caiba nos 100 MiB.
- **Limites conhecidos.** Quem assiste ao vídeo no instante da troca pode ver a reprodução parar, porque cada trecho é um pedido
  novo. Gravação muito longa pode ficar sem fala: a transcrição do vídeo vai num áudio só, no prazo do perfil de vídeo.
- **Fora daqui.** O desktop nativo ainda lê o anexo inteiro para a memória e mantém os 100 MiB.

## Saída ao vivo de ferramenta e imagem colada

`bash-output` lê só os shells abaixo do agente da sessão (pid do registro nativo
`<conta>/sessions/<pid>.json`), nunca a máquina inteira: antes, um convidado completo numa
sessão lia a saída de outra que rodasse o mesmo comando. No Windows os arquivos abertos do
shell vêm dos handles do processo (`NtQuerySystemInformation` + `GetFinalPathNameByHandleW`,
só arquivo de disco). `tool-progress` recusa id com quebra de linha no fim e pula linha que não
é UTF-8. A imagem colada só sai como `image/png`, `jpeg`, `gif` ou `webp`; qualquer outro tipo
(SVG incluído) vai como `application/octet-stream`, sempre com `nosniff`. A imagem de conversa
transferida (`transfer:`) e a do Arquivo seguem no Python, como o histórico delas.

## Verificação

As verificações focadas exercitam cache/429/reinício, concorrência e perda de
resposta do reset, posse dos auxiliares, upload/galeria, limites, Range e isolamento
de documentos. A criação e o login humano devem ser conferidos antes de retirar
o PR de rascunho.
