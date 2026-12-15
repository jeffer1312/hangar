# Docs de domínio

Como as skills de engenharia devem consumir a documentação de domínio deste repo.

## Antes de explorar, leia isto

Este repo é de **contexto único**, mas o arquivo de domínio **não** é o `CONTEXT.md` do padrão das
skills — ele não existe aqui e não deve ser criado. O vocabulário, as decisões de desenho e as
armadilhas medidas vivem em:

- **`AGENTS.md`** na raiz — arquitetura, comandos e as regras que todo trabalho precisa. As regras
  de cada área ficam na seção "Regras vigentes" de `docs/decisoes/<área>.md`, e a medição que as
  justificou, com a data, na entrada de mesmo título.
- **`README.md`** — arquitetura e tabela de rotas da API.
- **`docs/USAGE.md`** — o produto do ponto de vista de quem usa.
- **`docs/polish-backlog.md`** — dívida conhecida e o motivo de ela ainda não ter sido paga.
- **`docs/superpowers/specs/`** — research por assunto, com `arquivo:linha`.

Não há `docs/adr/`. Uma decisão nova de arquitetura entra em duas partes: o que foi decidido, como regra em "Regras
vigentes" da área (no `AGENTS.md` só quando todo trabalho precisa dela), e o que foi **medido**, com a
data, na entrada de mesmo título do `docs/decisoes/`. Criar um segundo
lugar de verdade é exatamente o defeito que este repo está tentando consertar.

## Use o vocabulário que já existe

Use os termos deste domínio com os sentidos abaixo.

| Termo | O que é | Onde mora |
|---|---|---|
| **servidor** | um backend Hangar a que **este celular** conversa | `localStorage`, chaves `cp_servers` / `cp_active` |
| **peer** | outra máquina que **este backend** alcança, para recado `servidor::sessao` | `backend/peers.json`, 0600, no disco do servidor |
| **conta** (ou perfil) | um config dir do Claude Code — `~/.claude-<nome>`, com credencial e histórico próprios | disco, marcador `.hangar-conta` |
| **motor** (engine) | um provedor não-Anthropic para uma sessão; só troca variáveis de ambiente | `~/.claude/engines.json` |
| **memória privada** | acervo do dono em um servidor, separado por projeto e reutilizado entre agentes e contas. A beta começa desligada. | `crates/hangar-memory` e `crates/hangar-server/src/memory.rs` |
| **projeto da memória** | escopo resolvido pelo servidor a partir da sessão privada. Worktrees e origens Git equivalentes compartilham a chave. Sem origem segura, a chave deriva do caminho canônico local. | `crates/hangar-memory/src/project.rs` |
| **nota** | registro do projeto com ID estável, revisões, validade, fonte opcional e vínculos. Pode representar uma decisão, uma solução ou um resumo. Esquecer uma nota cria uma marca de exclusão que prevalece sobre as revisões. | `crates/hangar-memory/src/store.rs`. O índice SQLite é reconstruível. |
| **captura** | leitura incremental de mensagens elegíveis para gerar o resumo de uma sessão. O modo manual é o padrão. Pausar a captura de um projeto preserva as notas e exclui do resumo o intervalo pausado. | `crates/hangar-server/src/memory/summary.rs` |
| **Sonho** (dreaming) | revisão fora da sessão. Na beta de memória, a máquina escolhida cria uma síntese vinculada às fontes do acervo local dos projetos habilitados. Com a beta desligada, revisa as transcrições e os arquivos de memória do Claude. | `crates/hangar-dream` e `crates/hangar-server/src/dream/` |
| **balanceamento** | a escolha, feita pelo servidor na abertura, da máquina onde nasce uma sessão nova cujo pedido não disse a máquina. Olha regras do dono, mesma pasta, trabalho não publicado e limites de carga; não move sessão já aberta e nunca vence a máquina escolhida à mão | spec em `docs/superpowers/specs/2026-11-27-balanceamento-de-sessoes-design.md` |
| **cofre** | as senhas do dono guardadas pelo Hangar, uma lista só, numa **máquina dona**; as outras máquinas pedem a ela pelos peers. Cada senha é **pedir sempre** (o uso por agente abre cartão de aprovação) ou **liberada**. Não é o chaveiro do sistema: a chave do cofre mora nele, e por isso um processo do mesmo usuário, o agente inclusive, consegue abrir o cofre; a aprovação barra o uso normal, não um agente decidido a burlá-la | máquina dona: a que tem o `vault.bin`, escolhida na tela Cofre |
| **Assistente** | o lugar onde o assistente proativo conversa com o dono: uma conversa única, aberta pelo ícone do Hangar no app e no desktop, que parece uma sessão mas não é. Junta resumo da manhã, avisos, cartões de tarefa sugerida e o que o dono escreve no campo de mensagem. Não aparece na lista de sessões | planejado em `docs/superpowers/plans/2026-12-15-assistente-proativo.md` |
| **rodada do assistente** | uma chamada curta e enxuta do modelo (`claude -p` sem CLAUDE.md, hooks nem skills, só com as ferramentas de leitura das integrações, de aviso e de sugerir tarefa), feita pelo servidor num horário ou quando o dono escreve no Assistente. Acrescenta mensagens ao Assistente; não abre sessão. Exemplo: a checagem das 14h que acha um pedido de revisão e deixa um cartão | idem |
| **tarefa sugerida** | cartão que uma rodada deixa no Assistente com título, contexto e os botões **Iniciar** (abre uma sessão nova já com o pedido) e **Ocultar**. Não executa nada sozinha | idem |

Sessão, pane e transcript também têm sentido fixo: **sessão** é a linha na lista do app,
**pane** é o retângulo do tmux, **transcript** é o `.jsonl` de onde vem o chat.

## Sinalize conflito com o que já está escrito

Se a sua proposta contradiz uma regra do `AGENTS.md` ou de `docs/decisoes/`, diga isso na cara em vez de sobrescrever
calado:

> _Contradiz a regra "Config e opção moram em MODAL" de `docs/decisoes/frontend.md` — mas vale reabrir porque…_

E o contrário também vale: **as regras envelhecem**. Verificado em 16/08/2026, a seção que diz que
a tela agregadora de Configurações "ainda não foi implementada" está errada — ela existe
(`settings/SettingsModal.svelte`), e três arquivos citados lá não existem mais. Achado negativo lido
numa regra ("não existe", "ainda não") precisa ser conferido no código antes de virar plano.
