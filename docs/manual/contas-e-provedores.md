---
titulo: Contas e provedores
categoria: comecar
resumo: As contas que as conversas usam, quanto resta de cada uma e como trocar.
icone: user
ordem: 30
onde: todos
ancora: composer-account
---
O Hangar usa as contas que você já tem nos agentes: a assinatura do Claude, a do ChatGPT para o
Codex e chaves de outros provedores.

## Ver as contas

Abra **Configurações › Contas e provedores**. No computador, as contas ficam em três grupos:

- **Assinaturas**: contas com login no Claude e no Codex.
- **Provedores para o Claude Code**: outros modelos rodando dentro do Claude Code.
- **Outros agentes**: chaves do Codex e do Pi, e os provedores ligados no OpenCode.

Cada conta mostra quanto já foi usado nas últimas 5 horas e na semana, e quando o uso reinicia. Acima
de 80% a barra muda de cor; acima de 90%, muda de novo.

## Adicionar ou entrar numa conta

- No computador, **Adicionar conta…** cria uma conta nova, e **Adicionar provedor…** liga outro
  modelo ao Claude Code.
- Para o OpenCode, escolha **Provedor para o OpenCode** em **Adicionar conta…** (no celular,
  **+ Provedor do OpenCode**) e entre com uma chave ou com a sua assinatura. A lista vem do OpenCode
  instalado no servidor.
- **Entrar** numa conta faz o login dela. No computador, numa conta do Claude, você escolhe em qual
  máquina e em qual perfil do navegador autorizar.
- Quando a conta avisa que o login vai vencer, use **Renovar login** antes do prazo.
- No computador, renomear, sair e remover ficam no menu de cada conta.

## Qual conta a conversa usa

A conta aparece junto da caixa de mensagem. Ao abrir uma conversa do Claude sem escolher a conta, a
tela já mostra a conta com mais folga por hora até a semana renovar: a folga que renova logo se perde
se ninguém a usar. Contas desligadas da troca automática ficam de fora.

Uma conta com 95% ou mais de uso cede a vez a outra com menos uso, e o aviso diz em qual conta a
conversa nasceu. Se todas estiverem assim, vale a que tiver mais folga.
Para usar a conta cheia mesmo assim, toque em **Abrir na <conta> mesmo assim**, na linha que aparece
junto da conta; **Desfazer** volta para a de mais folga.

Quando uma conversa do Claude bate o limite de uso, ela passa sozinha para outra conta Claude com
folga. Sem nenhuma com folga, fica parada até a cota voltar.

## Escolher a ordem das contas

Ponha na frente a conta que você quer gastar primeiro. A ordem é separada para Claude, Codex e Antigravity, e vale
para toda conversa sem conta escolhida, inclusive as que os agentes abrem.

- No computador, abra o cartão **Contas dos agentes** (o anel da conta, junto da caixa de mensagem) e arraste a conta. O clique direito
  traz **Abrir primeiro nesta conta**, mover e **Tirar da ordem**; **Automático** desfaz a ordem do agente.
- No celular, em **Configurações › Contas**, toque e segure a conta para ver as mesmas opções.
- Você também pode pedir a um agente: "agora abre só nesta conta" ou "volta ao automático".

O número mostra o lugar da conta; sem número, ela segue a escolha automática. Uma conta com 95% ou mais de uso cede a vez à próxima.
O Antigravity com terminal só abre a conta padrão: a ordem dele vale para a conversa sem terminal.

## Levar a conversa para outra conta

No computador, clique no anel da conta, junto da caixa de mensagem, e escolha outra conta. Dá para
levar a conversa para o Codex também.

## Dar uma etiqueta à conta

Escolha um ícone, uma cor e um nome curto para cada conta em **Etiqueta da conta**: cada sessão
mostra essa plaquinha. No computador, a opção fica no menu de cada conta.

## Continuar em outro agente

Numa conversa parada do Antigravity, abra a conta junto da caixa de mensagem e escolha uma conta
Claude ou Codex. No celular, toque na conta da folha de ajustes da conversa para abrir a escolha.
Confira a conta, o modelo e o esforço antes de confirmar. Perguntas e mensagens pendentes precisam
ser resolvidas antes da troca.

O histórico completo fica no Hangar. O novo agente recebe uma seleção de mensagens inteiras,
priorizando o pedido original e as mensagens recentes, e uma referência para consultar o restante.
Pensamentos, anexos e o estado interno das ferramentas não são reproduzidos no novo agente. A
próxima mensagem que você escrever será um pedido novo, separado desse contexto histórico.

Trocar entre contas Claude mantém a conversa pelo mecanismo que já existia; a seleção portável é
usada somente quando muda o agente.
