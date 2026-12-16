---
titulo: Gerador de casos da bancada de agentes
tipo: novo
onde: desktop
experimente: Rode hangar-server bench gen scan --suite <pasta da suíte> --repo <nome>=<clone>.
---

A bancada de agentes ganhou um gerador de casos: ele lê o histórico de qualquer repositório git, acha as mudanças que alteraram teste e código juntos e monta cada uma como rascunho de caso, já validado. Você revisa, aprova ou descarta. O enunciado pode vir da mensagem do commit ou de um comando seu (ticket, PR, issue), e a interface esperada pode ser escrita por uma sessão do Hangar, com a estimativa de custo antes.

A bancada também passou a abrir cada competidor na velocidade pedida (normal por padrão): o Codex não herda mais o Ultra Fast do seu config.toml, e o placar mostra a velocidade de cada um.
