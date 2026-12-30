---
titulo: O agente usa o token sem receber o valor real
tipo: melhoria
onde: todos
manual: cofre-de-senhas
experimente: Em Configurações › Cofre, ponha o site da API nos tokens que os agentes usam.
---

Quando a senha do cofre tem um site https, o comando do agente recebe um valor provisório, e o Hangar usa o real só nos pedidos a esse site.

Vale para agentes no Linux. Se um comando precisar da senha de outro jeito, como banco ou SSH, ligue "Entregar a senha real aos comandos" na entrada.
