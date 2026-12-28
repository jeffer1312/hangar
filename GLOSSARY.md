# Glossário

Termos de domínio do Hangar. Quando um nome já existe com outro sentido no código, cada contexto fica separado explicitamente para evitar colisão entre interface, rotas e crates.

## Conector (de trabalho / Missão)

- **Definição:** programa local cadastrado por manifesto (`manifest.json`) que o `hangar-server` executa por JSON-RPC em `stdin`/`stdout` para alimentar o painel de Missão com tickets, ações e revisões de código.
- **Exemplos:** conector de Jira/Help/Linear que lista tickets (`work_tracking/v1`), ações (`work_actions/v1`) e revisões (`work_review/v1`) na tela do Hangar.
- **Limites:** não expõe ferramentas MCP para os agentes, não carrega segredos no manifesto e não gerencia login OAuth no Hangar.
- **Referências:** [crates/hangar-connectors/src/manifest.rs](crates/hangar-connectors/src/manifest.rs), [docs/connectors/README.md](docs/connectors/README.md).

## Integração (Integração MCP)

- **Definição:** conexão a um servidor MCP externo — remoto (HTTP com OAuth ou token) ou local (`stdio` / comando na máquina, iniciado sob demanda) — cadastrada uma vez no `hangar-server` e compartilhada com todos os agentes que consomem o `/mcp/` do Hangar (v1: Claude, Codex e Antigravity). Na interface aparece como **Integrações**; no código usa `integrations` / `mcp_hub`. Cada cadastro tem um `id` único, permitindo múltiplas contas/instâncias do mesmo serviço (ex.: `gmail-pessoal` e `gmail-trabalho`).
- **Exemplos:** Gmail/Google Drive/Agenda via MCP remoto oficial do Google, Notion, Linear, Slack, Figma, Atlassian (Jira/Confluence), GitHub, Cloudflare, Sentry, Supabase ou um servidor MCP local executado via `npx` / binário.
- **Limites:** distinta de **Conector** (de trabalho/Missão). Na v1 expõe apenas ferramentas (`tools`), sem `resources` nem `prompts`. Segredos (tokens OAuth, chaves, `Client Secret`) ficam protegidos no **Armazenamento cifrado de integrações** e nunca são expostos aos agentes. Bloqueada por padrão em sessões com convidado ou par de fora.
- **Referências:** [crates/hangar-server/src/mcp/mod.rs](crates/hangar-server/src/mcp/mod.rs), [crates/hangar-registration/src/mcp_register.rs](crates/hangar-registration/src/mcp_register.rs), [crates/hangar-server/src/vault/store.rs](crates/hangar-server/src/vault/store.rs), [docs/decisoes/integracoes-mcp.md](docs/decisoes/integracoes-mcp.md).

## Descoberta sob demanda (e Integração fixada)

- **Definição:** modo padrão de exposição das **Integrações** no `/mcp/` do Hangar. Em vez de injetar todos os schemas de todas as integrações em toda conversa, o `/mcp/` expõe poucas ferramentas fixas (listar integrações, consultar ferramentas de uma integração e executar uma ferramenta). Uma **Integração fixada** é uma integração favorita que o dono marca para aparecer diretamente no catálogo do `/mcp/`.
- **Exemplos:** ter Gmail, Drive, Notion, Linear e Slack conectados no Hangar gastando apenas poucas ferramentas no contexto inicial, e deixar só o Linear fixado se for usado em quase toda sessão.
- **Limites:** evita sobrecarga de contexto nos agentes e não depende de recarga dinâmica de catálogo (`list_changed`) em todos os harnesses. Na v1 cobre apenas `tools`.
- **Referências:** [crates/hangar-server/src/mcp/mod.rs](crates/hangar-server/src/mcp/mod.rs), [docs/decisoes/integracoes-mcp.md](docs/decisoes/integracoes-mcp.md).

## Política de permissão da integração

- **Definição:** regra configurada por **Integração** que define quais chamadas dos agentes passam direto e quais exigem confirmação do dono no Hangar.
  - **Leitura livre + aprovação na escrita (padrão):** chamadas marcadas pelo servidor MCP com `readOnlyHint: true` passam direto; qualquer outra chamada (escrita explícita ou sem anotação `readOnlyHint`) abre cartão de aprovação no Hangar (no molde do Cofre), com opção **"Sempre liberar esta ferramenta"** naquela integração.
  - **Tudo liberado:** todas as chamadas da integração passam sem cartão do Hangar.
  - **Só leitura:** chamadas que não sejam de leitura confirmada são recusadas pelo Hangar.
- **Exemplos:** permitir que qualquer sessão sua busque e leia e-mails no Gmail sem interromper, abrir cartão no desktop/celular antes de enviar um e-mail ou apagar um arquivo no Drive, e liberar pontualmente uma ferramenta de um MCP local antigo que não envia `readOnlyHint`.
- **Limites:** aplica-se apenas a sessões do dono nesta máquina (respeitando eventual **Filtro por projeto**) e à **Assistente de voz** (leitura livre, escrita com confirmação); sessões com convidado ou par de fora permanecem bloqueadas por padrão, como ocorre no WhatsApp.
- **Referências:** [crates/hangar-server/src/vault/requests.rs](crates/hangar-server/src/vault/requests.rs), [crates/hangar-server/src/mcp/whatsapp.rs](crates/hangar-server/src/mcp/whatsapp.rs), [crates/hangar-server/src/mcp/identity.rs](crates/hangar-server/src/mcp/identity.rs).

## Filtro por projeto

- **Definição:** restrição opcional configurada em uma **Integração** para limitar em quais projetos (diretórios/workspaces) ela fica disponível para os agentes. Sem filtro, a integração vale para todas as sessões do dono nesta máquina.
- **Exemplos:** deixar o Gmail pessoal disponível em todas as sessões, mas restringir o MCP do banco ou Jira da empresa apenas às sessões abertas nos repositórios daquele trabalho.
- **Limites:** não libera acesso para sessões com convidado ou par de fora.
- **Referências:** [crates/hangar-projects/Cargo.toml](crates/hangar-projects/Cargo.toml).

## Armazenamento cifrado de integrações

- **Definição:** armazenamento local cifrado com `AES-256-GCM` usando chave no chaveiro do sistema operacional (mesmo mecanismo criptográfico do Cofre), inicializado automaticamente pelo Hangar para guardar tokens OAuth, chaves Bearer e `Client Secret` das integrações.
- **Exemplos:** guardar o `refresh_token` do Google ou o token OAuth do Linear sem exigir que o dono tenha ativado o Cofre manual antes.
- **Limites:** estritamente isolado das entradas manuais do Cofre — tokens e segredos de integrações nunca aparecem em `vault_list` nem podem ser lidos pelas ferramentas `vault_*` dos agentes.
- **Referências:** [crates/hangar-server/src/vault/store.rs](crates/hangar-server/src/vault/store.rs).

## Proteção de conteúdo externo

- **Definição:** camada aplicada pelo `hangar-server` nas respostas vindas de servidores MCP externos: limite de tamanho (corte configurado, ex.: 64 KiB) e marcação explícita avisando o agente de que o conteúdo veio de terceiros e não deve ter instruções obedecidas.
- **Exemplos:** impedir que um e-mail malicioso no Gmail ou um comentário em issue no GitHub dê ordens escondidas ao agente (prompt injection) ou despeje megabytes no contexto.
- **Limites:** segue a mesma linha de defesa já usada nas ferramentas de WhatsApp; não substitui a política de permissão de escrita.
- **Referências:** [crates/hangar-server/src/mcp/whatsapp.rs](crates/hangar-server/src/mcp/whatsapp.rs).

## Camada de memória

- **Definição:** divisão da memória privada do Hangar pelo alcance do que a nota vale. São três: **Projeto** (vale só no repositório ou pasta da sessão), **Pessoal** (vale em qualquer projeto e agente do dono) e **Conhecimento** (referência reutilizável por tema, consultada quando o tema aparece). A camada decide quando a nota entra na sessão; a categoria (Decisão, Nota, Solução, Resumo, Entrada) continua dizendo o que a nota é. Cada camada extra é um acervo OKF próprio, em `private/_pessoal` e `private/_conhecimento`, e as ferramentas dos agentes citam as notas delas pelo ID qualificado (`pessoal:decisions/sem-emojis`, `conhecimento:rust/cargo-xwin`); a nota do projeto mantém o ID sem prefixo.
- **Exemplos:** "a resposta é sempre em português brasileiro com acentos" é Pessoal; "como compilar Rust para Windows com `cargo xwin`" é Conhecimento no tema `rust`; "a rota `/internal` sobe o `RUST_SERVER_PROTOCOL`" é Projeto do Hangar.
- **Limites:** as três são privadas do dono. As três se replicam sozinhas entre as máquinas do dono (as da frota), sem aprovação por projeto. A publicação para a equipe continua sendo só de decisões de projeto. Quem mantém as notas são os agentes, sem edição humana arquivo a arquivo: o que é capturado sozinho das sessões entra no Projeto, a nota gravada de propósito pelo agente leva a camada que ele escolher, e o Sonho eleva para Pessoal ou Conhecimento o que não é só do projeto e junta duplicatas por conta própria. O histórico Git de cada camada guarda as versões anteriores.
- **Referências:** [crates/hangar-memory/src/layer.rs](crates/hangar-memory/src/layer.rs), [crates/hangar-memory/src/brief.rs](crates/hangar-memory/src/brief.rs).

## Memória Pessoal

- **Definição:** camada de memória com as preferências e regras do dono que valem em qualquer projeto e em qualquer agente com a memória do Hangar (Claude, Codex, Pi, omp e Antigravity). No início de toda sessão entra o índice dela, uma linha por nota com título e primeira frase, como o `MEMORY.md` do Claude; o texto completo vem por consulta pelo ID.
- **Exemplos:** escrever sem emojis; não usar "rampa" para carga; decidir pela opção recomendada sem perguntar o óbvio.
- **Limites:** com a memória ligada, o Sonho não gera mais o `memoria-do-usuario.md`: a importação do Claude traz uma nota por seção `## ` do arquivo, e o Sonho passa a consolidar a camada sozinho. Enquanto o arquivo continuar na pasta `rules/` da conta, o Claude Code o carrega por conta própria e o conteúdo fica nos dois lugares. O Kimi não recebe a memória do Hangar. Não guarda segredo nem detalhe de um projeto só.
- **Referências:** [crates/hangar-memory/src/portable/claude.rs](crates/hangar-memory/src/portable/claude.rs), [crates/hangar-memory/src/brief.rs](crates/hangar-memory/src/brief.rs).

## Conhecimento (camada de memória)

- **Definição:** camada de memória com referência reutilizável entre projetos, organizada por tema de um segmento só (`rust`, `kubectl`, `delphi`, `geral`). No início da sessão entram as notas dos temas que combinam com a pasta dela, lidos na raiz do Git e nas subpastas do primeiro nível (um `Cargo.toml` chama `rust`, arquivos `.pas` chamam `delphi`, e `geral` vem sempre), com teto de tamanho, mais uma linha com os outros temas e a contagem de cada um. O resto vem pela busca: a explícita olha as três camadas, e a automática roda só no primeiro pedido da conversa.
- **Exemplos:** convenções de Rust da casa, como usar o kubectl nos clusters, como subir uma VM de teste.
- **Limites:** não é preferência de comportamento (isso é Pessoal) nem decisão de um repositório (isso é Projeto). Nota sem tema não entra nesta camada. Tema que não combina com a pasta não entra no início, mas continua encontrável pela busca.
- **Referências:** [crates/hangar-memory/src/layer.rs](crates/hangar-memory/src/layer.rs), [crates/hangar-memory/src/recall.rs](crates/hangar-memory/src/recall.rs).

## Grafo de memória

- **Definição:** as ligações entre notas da memória (links Markdown OKF de uma nota para outra), em qualquer camada. Cada nota guarda os links que saem dela; o link para outra camada usa o caminho relativo até a pasta dela (`../../_pessoal/decisions/sem-emojis.md`). Os agentes criam os links: ao gravar, com as até cinco notas parecidas que o servidor devolve das três camadas; no Sonho, que liga notas relacionadas, também a notas do catálogo das camadas, e corrige os links de notas fundidas, superadas ou elevadas. A busca do primeiro pedido traz junto até duas notas ligadas às que encontrou, um nível só.
- **Exemplos:** a decisão de projeto "a rota `/internal` sobe o protocolo" ligada ao tema `rust` do Conhecimento; a preferência Pessoal "sem emojis" ligada às decisões de projeto que a aplicaram.
- **Limites:** os links que chegam (`backlinks`) são calculados dentro de cada acervo: a nota Pessoal não lista os projetos que apontam para ela. A camada não tem link de volta para um projeto, cuja pasta muda de máquina para máquina; a origem da nota elevada fica no `evidence`. Link para nota apagada ou superada é corrigido pelo Sonho, nunca à mão.
- **Referências:** [crates/hangar-memory/src/store/hit.rs](crates/hangar-memory/src/store/hit.rs), [crates/hangar-memory/src/recall.rs](crates/hangar-memory/src/recall.rs).

## Player do PC

- **Definição:** cartão do desktop nativo que mostra e comanda o que toca no computador do servidor desta máquina, lido do controle de mídia do sistema (MPRIS no Linux, SMTC no Windows): capa, título, artista, posição, tocar/pausar, anterior, próxima, seek e volume. Com mais de um app tocando, um seletor escolhe qual aparece, rotulado pelo nome do app com o título da faixa; a escolha vale até outro app passar a tocar. Os agentes e a voz ao vivo usam as mesmas rotas pela ferramenta `music` do MCP do Hangar.
- **Exemplos:** pausar um vídeo do navegador pelo cartão no rodapé da barra lateral; pular a faixa do Spotify ou do VLC pelo botão de nota musical no trilho ou na faixa de abas; pedir "pausa a música" a um agente.
- **Limites:** não é integração com app específico: sem login, busca, fila nem playlists. Seek e volume dependem do app; o Windows não tem volume por app; o macOS não tem leitor. Só o servidor da mesma máquina do app, só o dono, e só no desktop nativo (sem web nem Expo). Configurações › Aparência › Player do PC escolhe entre cartão, faixa e escondido; escondido só sai da tela, e agentes e voz continuam comandando. Windows ainda sem prova numa máquina real.
- **Referências:** [crates/hangar-music/](crates/hangar-music/), [crates/hangar-server/src/music.rs](crates/hangar-server/src/music.rs), [desktop-native/src/app/music.rs](desktop-native/src/app/music.rs); decisão em [docs/decisoes/plataforma.md](docs/decisoes/plataforma.md#player-do-pc-pelo-controle-de-mídia-do-sistema-16122026).
