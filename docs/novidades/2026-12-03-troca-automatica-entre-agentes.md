---
titulo: Troca automática de conta e de agente quando o limite bate
tipo: novo
onde: todos
experimente: Abra Configurações → Troca automática para escolher as contas e a ordem dos agentes, ou troque de agente direto no seletor de modelos da conversa.
animacao: troca-automatica-agentes
ancora: settings-limit-switch
---

Quando uma conta atinge o limite de uso no Claude, Antigravity, Codex ou Kimi, a conversa continua na mesma sessão: o Hangar tenta primeiro outra conta com folga do mesmo agente e, se não houver, segue a ordem configurada para passar ao próximo agente. Você também pode alternar entre os quatro agentes direto pelo seletor de modelos da conversa.

Em Configurações → Troca automática, você escolhe quais contas participam, define a ordem de prioridade entre Claude, Antigravity, Codex e Kimi e pode ligar ou desligar a passagem para outro agente.

Na mudança entre agentes, o Hangar leva o contexto da conversa para o novo modelo continuar de onde parou, com um divisor marcando o ponto da troca. Se um turno ainda estiver rodando quando você pedir a troca pelo seletor, ela fica agendada para o fim do turno.
