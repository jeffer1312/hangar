---
titulo: Hangar mais leve no processador
tipo: melhoria
onde: todos
---

O servidor do Hangar gasta menos processador com muitas sessões abertas: a busca atualiza só as conversas que mudaram, a lista de sessões consulta o Git e os processos com menos frequência, e respostas grandes chegam sem travar as outras.

No app do computador, as animações param quando a janela fica fora de foco ou vai para a bandeja, a janela fora de foco desenha no máximo 30 quadros por segundo, e as páginas e o navegador da conversa pausam enquanto a janela está escondida.
