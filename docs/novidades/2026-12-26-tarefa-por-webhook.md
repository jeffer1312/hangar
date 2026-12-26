---
titulo: Tarefa que roda quando chega um aviso
tipo: novo
onde: todos
experimente: Em Configurações › Tarefas agendadas, clique em Nova tarefa e escolha Webhook em Quando executar.
animacao: tarefa-por-webhook
ancora: scheduled-tasks
manual: tarefas-agendadas
app: 26
---

A tarefa agendada agora também pode esperar um aviso de fora: o CI da `main` falhou no GitHub, e um agente já começa a investigar.

O modelo "CI falhou na main" vem pronto, com as condições preenchidas, e um agente pode cadastrar o endereço no repositório para você. Outros serviços que mandam webhook também servem. Com o PC desligado, o aviso fica guardado por até 24 horas e a tarefa roda quando ele voltar. Em "Avisos recebidos" você vê o que rodou, o que foi ignorado e por quê.

Precisa da máquina ligada ao Hangar Connect.
