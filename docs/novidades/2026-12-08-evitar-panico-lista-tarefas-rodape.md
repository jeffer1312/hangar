---
titulo: Aplicativo desktop não fecha mais ao concluir turno com lista de tarefas aberta
tipo: correcao
onde: desktop
---

Corrigido um fechamento inesperado no aplicativo desktop que podia ocorrer quando uma sessão com lista de tarefas aberta alternava entre trabalhando e parado e recebia novos eventos da conversa. Os caches internos das linhas agora acompanham o movimento da lista entre a barra de rodapé e a conversa, além de serem zerados por completo na troca de sessão.
