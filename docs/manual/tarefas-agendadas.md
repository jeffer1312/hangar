---
titulo: Tarefas agendadas
categoria: sessoes
resumo: Deixe um pedido para o agente executar numa data, em dias da semana, em intervalos ou quando chega um aviso.
icone: clock
ordem: 20
onde: todos
ancora: scheduled-tasks
---
Uma tarefa agendada manda um pedido ao agente na hora que você escolher. Ela roda mesmo com o app
fechado, enquanto a máquina escolhida estiver ligada.

## Criar uma tarefa

1. Abra **Configurações › Tarefas agendadas** e escolha o servidor.
2. Clique em **Nova tarefa**.
3. Dê um nome e escreva em **O que o agente deve fazer?** o pedido que vai a cada execução.
4. Em **Quando executar**, escolha **Uma vez** (data e horário), **Dias da semana**, **Intervalo**
   ou **Webhook** (quando chega um aviso, explicado abaixo). O horário é o da máquina em que a tarefa roda; o formulário mostra qual é.
5. Clique em **Criar tarefa**.

## Rodar quando chega um aviso (webhook)

Serve para o que não tem hora marcada: o CI da `main` falhou, e o agente investiga. A máquina precisa
estar ligada ao Hangar Connect.

1. Em **Quando executar**, escolha **Webhook** e, em **Quem avisa**, **GitHub** ou **Outro serviço**.
   No GitHub, o aviso **CI falhou na main** já vem com as condições preenchidas.
2. Em **Só executar quando**, mude ou acrescente condições. O campo começa com `body.` (o conteúdo do
   aviso), `headers.` ou `query.`. O aviso que não bate com todas fica registrado e não abre conversa.
3. O pedido pode levar partes do aviso, como o link do CI. No app do desktop, use os botões embaixo do
   pedido; em qualquer app, escreva o campo entre chaves duplas: `{{body.workflow_run.html_url}}`.
4. Clique em **Criar tarefa**. O endereço e o segredo aparecem uma vez só. No GitHub, use **Pedir para
   um agente cadastrar** ou copie os dois para **Settings › Webhooks** do repositório.

- **Conferir assinatura** recusa o aviso de quem não tem o segredo. Sem ela, qualquer pessoa com o
  endereço faz a tarefa rodar. O segredo é sorteado pela sua máquina: cadastre o mesmo em quem avisa.
- **Juntar avisos repetidos** transforma vários avisos do mesmo commit numa execução só.
- **PC desligado:** o aviso fica guardado por até 24 horas e a tarefa roda quando ele voltar. Se o
  serviço do Hangar Connect estiver fora do ar na hora, quem avisa não consegue entregar, e o GitHub
  não reenvia sozinho: use **Redeliver** em Settings › Webhooks.
- Uma tarefa roda até 10 vezes por hora; o que passar disso espera.
- **Avisos recebidos**, nas ações da tarefa, mostra os últimos 100: o que rodou, o que foi ignorado e
  por quê. **Trocar endereço e segredo** faz o endereço atual parar de receber na hora.
- O texto do aviso vem de fora. Ele chega ao agente marcado como dado não confiável, mas escolha a
  permissão da tarefa pensando nisso.

## Onde ela roda

- **Nova conversa a cada execução**: você escolhe a pasta do projeto, o agente, a conta e o modelo.
  Ligando **Criar uma worktree para cada execução**, cada vez trabalha numa cópia própria do projeto.
- **Uma conversa existente**: o pedido vai para uma conversa aberta, com o agente e a conta dela. Se
  ela estiver ocupada, o pedido entra na fila. Se a conversa for fechada ou recomeçar do zero, a
  tarefa não envia e pede um novo destino.

## Acompanhar e mudar

A lista mostra a próxima execução, a última tentativa e **Abrir conversa** para ver o que o agente
fez. Nas ações de cada tarefa você edita, pausa, ativa, executa agora ou exclui.

- **Pedido enviado** quer dizer que o agente recebeu o pedido, não que terminou o trabalho.
- Pausar não interrompe um pedido que o agente já recebeu.
- Na conversa, o pedido aparece como um cartão com o nome da tarefa. **Ver detalhes** mostra o texto completo, com as chaves escondidas.
- Excluir a tarefa mantém as conversas que ela já criou.

## Com a máquina desligada

Se a máquina estava desligada no horário, a tarefa tenta uma vez quando ela volta, sem repetir todos
os horários perdidos. Uma tarefa marcada **Entrega não confirmada** não é reenviada sozinha: confira
a conversa antes de usar **Executar agora**.
