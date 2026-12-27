# Decidir as diferenças antes de copiar

> **For agentic workers:** execute a sua frente inteira. O mock aprovado é contrato: textos, ordem das telas e o que vem marcado.

**Goal:** ao ligar a principal, e sempre que aparecer algo diferente, a pessoa diz o que fazer com cada coisa antes de qualquer
cópia, confere um resumo, confirma, e pode desfazer. Substitui "Deixar todas iguais" e "Para você escolher".

**Por que:** a pessoa tinha limpado a principal, tocou em "Deixar todas iguais" e as skills, plugins e preferências que ela havia
tirado voltaram das outras máquinas. A tela não dizia que a principal também recebia.

**Mock aprovado (27/12/2026):** `docs/mocks/2026-12-27-decidir-diferencas/mock.html` (`?m=desk` e `?m=mob`), `folha-desktop.webp` e
`folha-celular.webp`. A legenda embaixo, o cursor e os nomes são só do vídeo.

## A tela

1. Vem depois de "Tudo ligado" na escolha da principal, quando há diferença, e abre também de Configurações › Máquinas
   (cartão com o resumo e o botão "Ver e decidir"). "Decidir depois" fecha; o aviso "Falta decidir" continua em Configurações.
2. Um cartão por tipo do que a principal não tem (skills, plugins, agentes e comandos, chaves, hooks e ajustes), com a contagem, onde está, e
   três escolhas: **Deixar só lá** (marcada), **Trazer para todas**, **Apagar de lá**. Uma linha diz o que a escolha marcada faz.
   "Ver quais" abre a lista com nome, o que faz, e a escolha de cada item, que vence a do cartão.
3. Cartão "Só na principal", se houver: **Mandar para as outras** (marcada) e **Não mandar**. O que foi apagado numa das outras vem em "Não mandar".
4. Cartão "Diferentes", se houver: **Usar a da principal** (marcada), **Usar a de lá**, **Cada uma com a sua**. "Usar a de lá" no cartão só existe quando
   cada item tem uma única outra versão; no item aparecem as máquinas pelo nome. Item que a principal não tem e que existe com versões diferentes nas outras
   entra aqui, sem "Usar a da principal", e vem em "Cada uma com a sua".
5. "Vai acontecer isto": uma linha por efeito, com a contagem e quais. Confirmar e Voltar. Sem efeito nenhum além de deixar, o Continuar já conclui.
6. "Fazendo…" com andamento por linha, falha com o motivo na linha; "Pronto", com Concluir e **Desfazer**.
7. Depois de concluir, o cartão em Máquinas mostra "Última mudança" com Desfazer enquanto o servidor a guardar.

Item que não dá para apagar (`can_delete: false`) fica em "Deixar só lá" quando o cartão vai para "Apagar de lá", e a linha do cartão diz quantos.

## Contrato do servidor

- `POST /api/main-machine/differences/sync`, `/copy` e `/ignore` aceitam `batch` (1 a 32 letras ou números, criado pelo app): tudo de uma confirmação
  leva o mesmo. Sem ele, tudo como hoje. O lote segue na ordem à principal (`Order`) e na liberação (`Release`), e assim chega a quem aplica, também a quem estava desligado.
- `POST /api/main-machine/undo` `{"batch": "..."}`: só na principal. Noutra máquina, 409 `main_machine_not_main`. Lote desconhecido, 404 `main_machine_batch_unknown`. Responde a visão.
- A visão (`GET /api/main-machine`) ganha: `can_undo: true` e `batches: [{"id", "at", "state": "applied" | "undoing" | "undone" | "partial", "failures": [{"entry", "name"?, "code", "detail"?}]}]`,
  do mais novo ao mais velho, com o que esta máquina fez em cada lote. Cada diferença ganha `about` (o que ela faz, até 140 letras; ausente se não houver).
- **Diário do lote.** Em toda máquina, antes de gravar, apagar ou ignorar uma entrada de um lote, guarda-se em `~/.hangar/main-machine/undo/<lote>/` (0700; arquivos 0600) o estado de antes: ausente, ou o
  pacote da entrada (`entries::pack`), mais o acerto (`base`, `held`, `ignored`) e o hash que ficou. Quem mandou a própria versão guarda só o acerto. O segundo registro da mesma entrada no lote conserva o "antes" do primeiro.
  Guardam-se os 5 lotes mais novos, por 7 dias.
- **Desfazer.** A principal tira as liberações do lote, publica `undone: [lotes]` na resposta de `entries` e devolve o que ela tinha, em ordem inversa. Quem segue, na rodada seguinte e antes de comparar, desfaz os lotes de `undone` que
  ainda não desfez. Entrada cujo hash já não é o que o lote deixou não é tocada e aparece em `failures` com `config_sync_item_changed`. No fim, a diferença volta como era: `only_here`, não `gone_main`.
  A repetição é inofensiva, e o reinício no meio continua.
- **Apagar alcança as contas.** Hoje o espelho não tira das contas o que sai do principal. Ao apagar variável, preferência solta, servidor MCP ou plugin, tira também das contas espelhadas, só onde o valor é o mesmo que o principal tinha.
  Com isso `can_delete` passa a valer para `claude_mcp` e `claude_settings` (fora das chaves que o Hangar controla).
- `CLIENT_API` 80. Rotas e códigos novos em `routes.rs`, `API_ROUTES` e `SERVER_CODES`, e em `docs/server-api.md`.
- Segredo nunca em log, erro, evento ou visão. O diário do lote pode conter chave: nunca sai da máquina e entra na lista do que a leitura remota recusa.

### Ajustes depois da revisão do plano (valem sobre o texto acima)

1. **O que já desce sozinho continua descendo.** Regras, chaves e ajustes do Hangar que a principal tem vão às outras ao ligar, como hoje, com cópia e aviso do que trocaram. A pergunta é sobre o que
   a principal não tem e sobre o que só vai com o toque; "Nada disso foi copiado ainda" fala dos cartões mostrados.
2. **Apagar leva o que a pessoa viu.** A liberação sem hash de um lote leva `seen: [hashes]`, juntados das máquinas que mostraram a diferença. Quem tem outro conteúdo fica com o dele, e a diferença aparece.
3. **O diário guarda o caminho do backup quando a gravação moveu pasta, arquivo ou link**, e desfazer o move de volta inteiro (com `.git`, dependências e link). O pacote é só para valor solto. Plugin é reinstalado.
4. **Desfazer dá um passo no contador** (`State::step`), acorda as outras, e `undone` vai também na resposta `same: true`. Resposta guardada em memória não aplica liberação de lote desfeito.
5. **A principal devolve o dela primeiro** e só então, numa gravação só do estado, tira as liberações e publica `undone`. Enquanto isso `entries` responde ocupada. Em quem segue, plugins por último.
6. **A remoção do desfazer é própria**, sem passar por `can_delete`: alcança tudo o que o lote criou (Codex, barra de status, `ref:`, `marketplace:`), e o diário registra também o que veio junto (script do hook, origem do plugin).
7. **Primeiro contato aplica as liberações de lote**: copiar, só o que falta; apagar, só o `seen`. As sem lote continuam marcadas como vistas.
8. **Só "deixar" não vira lote para desfazer:** sem efeito, o Continuar conclui, sem tela de Desfazer. Máquina que estava desligada pergunta de novo quando ligar; é outra diferença.
9. **O que só vai com o toque e já teve acerto (`base`) também distingue apagado de nunca visto:** `gone_here` e `gone_main` valem para ele. Sem acerto, fica `only_main` e `only_here`.
10. **Quem segue declara que sabe desfazer** ao pedir `entries` (parâmetro `undo=1`), e a principal só entrega liberação de lote a quem declara, menos a cópia do que vai sozinho, que protege a versão de quem já tem. Se alguma máquina ligada e envolvida não tem `can_undo`, o app avisa no resumo e manda tudo sem `batch`,
    sem oferecer Desfazer. Máquina desligada não esconde o Desfazer: o fim diz que ela volta quando ligar.
11. **Desfazer pega a mesma trava das ordens** (`ordering`), e ordem de lote já desfeito é recusada com `main_machine_batch_undone`, em quem manda e na principal. Trocar a principal encerra os lotes: `batches` fica vazio e o Desfazer some.
12. **O diário vencido só se limpa depois de ler `undone` da principal.** Lote desfeito que a máquina já não guarda aparece em `failures` com `main_machine_undo_expired`.
13. **Um pedido só por máquina.** Com lote, o app manda um pedido só por máquina, em `/sync`, com `missing` no que é cópia e `version` com o que a tela mostrou; versão que mudou depois falha com `config_sync_item_changed`. Sem lote, continuam os dois pedidos de antes.
14. **A versão da principal também é a que a tela mostrou** (`main_version`): mudou desde então, a entrada falha com `config_sync_item_changed`.

## Contrato dos apps

Função pura, igual em `packages/core/src/mainMachine.ts` e `desktop-native/src/api/main_machine.rs`, com os casos em `mainMachine.fixtures.json`:

- `decisionCards(differences, main)`: cartões na ordem skills, plugins, agents, keys, other (o que falta na principal), `from_main`, `different`.
- Escolhas: `leave`, `bring`, `delete` · `send`, `leave` · `main`, `there` (com o servidor), `leave`. A do item vence a do cartão.
- `decisionSummary(cards, choices)`: o que entra, o que é apagado, o que muda de versão, o que fica.
- `decisionTasks(cards, choices)`: `bring` e `send` vão por `/copy`; `main`, `there` e `delete`, por `/sync`; `leave`, por `/ignore`; todos com o mesmo `batch`.
- Apagado numa máquina (`gone`): se falta na principal, entra nos cartões do que falta; se ela ainda tem, em `from_main`.
- Desfazer só aparece se todas as máquinas do lote disseram `can_undo`. Se alguma for antiga, a tela de resumo avisa que não vai dar para desfazer.
- A descrição em outro idioma passa pela tradução que já existe (`/api/config-sync/translate`), sem travar a lista.

## Divisão

### Task 1: Servidor (`crates/`, `docs/server-api.md`)

- [x] **Step 1: Lote e diário** — `batch`, estado de antes por entrada, `about`, `can_undo`, `batches` e `compared` na visão
- [x] **Step 2: Desfazer** — rota, anúncio às outras, conferência do hash, retomada e nova tentativa
- [x] **Step 3: Apagar alcança as contas** — e `can_delete` ampliado

### Task 2: Celular e core (`packages/core/`, `mobile/`)

- [x] **Step 1: Regra pura e casos comuns** — cartões, escolhas, resumo e pedidos em `mainMachine.fixtures.json`
- [x] **Step 2: Tela** — cartões, resumo, andamento, Desfazer e o cartão em Máquinas

### Task 3: Computador (`desktop-native/`)

- [x] **Step 1: A mesma regra em Rust** — com os mesmos casos
- [x] **Step 2: Tela** — a mesma do celular, no formato do computador

Textos em `messages/*.json` já estão prontos (`main_machine_decide_*`); faltou algum, avise no relato em vez de criar repetido. Texto que ficou sem uso sai no fim.

## Limites da execução

- Ninguém compila, roda teste, commita ou mexe em git. Testes do comportamento são escritos e não rodados; o check é um só, no fim, da sessão principal.
- Identificador novo em inglês, comentário curto em português, sem data, medida ou nome de pessoa ou máquina.
- Teste sem relógio real nem espera fixa; dublê só na rede entre máquinas.
