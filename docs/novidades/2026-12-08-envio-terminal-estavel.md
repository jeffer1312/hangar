---
titulo: Envio de mensagens em sessões com terminal mais confiável
tipo: correcao
onde: todos
---

Sessões com terminal não travam mais o envio quando o painel de agentes do Claude Code ultrapassa 5 subagentes (`↓ N more`), nem quando o canal direto do plugin ou o socket já podem entregar sem usar o teclado.

No Antigravity em terminal, enviar apenas `?` no Linux e no macOS agora entra como texto sem abrir o menu de atalhos, e a fila travada por uma entrega incerta antiga é liberada automaticamente depois que você segue a conversa pelo terminal (a mensagem incerta é marcada como desistida, sem reenvio automático).
