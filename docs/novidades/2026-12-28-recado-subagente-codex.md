---
titulo: Contagem de subagentes após um recado
tipo: correcao
onde: todos
---

No Codex, um recado enviado a um subagente que já terminou podia fazer o contador voltar a subir sem que ele tivesse começado outra tarefa. Agora o contador mantém o estado do subagente até haver sinal de novo trabalho.
