---
tipo: melhoria
onde: todos
---
# Busca e leitura de conversas entre máquinas e filhas remotas

Seus agentes agora conseguem pesquisar assuntos em conversas de todos os seus PCs (`fleet_search`), ler as últimas mensagens de outra sessão viva ou arquivada sem precisar acordá-la (`session_read`), e acompanhar ou responder perguntas de filhas abertas em outra máquina (`child_status`, `child_answer` e `hangar-send --responder servidor::filha`).

### Como aproveitar

- Pergunte sobre algo discutido em outro PC e o agente busca diretamente na frota com `fleet_search`, trazendo o alvo pronto para leitura.
- Use `session_read` para puxar contexto de outra conversa (viva ou arquivada, local ou remota) em modo somente-leitura, sem gastar um turno na sessão destino.
- Ao delegar tarefas com `new_session(..., link: true)` para outra máquina, o pai agora acompanha respostas longas (`child_status`) e responde perguntas (`child_answer` / `--responder`) da mesma forma que faz com filhas locais.
