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

Quatro palavras deste domínio se confundem entre si. Use-as como definidas aqui:

| Termo | O que é | Onde mora |
|---|---|---|
| **servidor** | um backend Hangar a que **este celular** conversa | `localStorage`, chaves `cp_servers` / `cp_active` |
| **peer** | outra máquina que **este backend** alcança, para recado `servidor::sessao` | `backend/peers.json`, 0600, no disco do servidor |
| **conta** (ou perfil) | um config dir do Claude Code — `~/.claude-<nome>`, com credencial e histórico próprios | disco, marcador `.hangar-conta` |
| **motor** (engine) | um provedor não-Anthropic para uma sessão; só troca variáveis de ambiente | `~/.claude/engines.json` |
| **sonho** (dreaming) | passada fora da sessão que relê as transcrições de um projeto e corrige a pasta `memory/` do Claude Code: confere cada nota, marca a velha com data, junta duplicadas e refaz o `MEMORY.md`. Não é a nota que o agente grava durante a sessão, nem a compactação do contexto | uma máquina sonha por todas; spec em `docs/superpowers/specs/2026-11-13-sonho-da-memoria-design.md` |
| **balanceamento** | a escolha, feita pelo servidor na abertura, da máquina onde nasce uma sessão nova cujo pedido não disse a máquina. Olha regras do dono, mesma pasta, trabalho não publicado e limites de carga; não move sessão já aberta e nunca vence a máquina escolhida à mão | spec em `docs/superpowers/specs/2026-11-27-balanceamento-de-sessoes-design.md` |
| **cofre** | as senhas do dono guardadas pelo Hangar, uma lista só, numa **máquina dona**; as outras máquinas pedem a ela pelos peers. Cada senha é **pedir sempre** (o uso por agente abre cartão de aprovação) ou **liberada**. Não é o chaveiro do sistema: a chave do cofre mora nele, e por isso um processo do mesmo usuário, o agente inclusive, consegue abrir o cofre; a aprovação barra o uso normal, não um agente decidido a burlá-la | máquina dona: a que tem o `vault.bin`, escolhida na tela Cofre |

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
