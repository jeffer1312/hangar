---
name: verify
description: Prova de uma mudança no hangar pelo uso real (servidor, front, desktop ou celular) compilando e subindo o que mudou. Use só quando o dono pedir para rodar, testar ou ver a mudança funcionando na máquina dele; sem pedido, vale a conferência do AGENTS.md.
---

# Verificar uma mudança no hangar

Só com pedido do dono na mensagem do turno: esta skill compila e sobe servidor ou app. Pedido ver funcionando, a prova é o uso real; teste automatizado roda se ele pedir teste.

1. Suba só o que a mudança toca, da raiz do checkout, em segundo plano, e confira que respondeu:
   - servidor: `scripts/cargo-pinned build -p hangar-server` (um build por vez na máquina). O Hangar instalado já ocupa a 8765 e o `hangar-server-command` prefere o binário instalado, então suba o recém-compilado numa porta livre e guarde o token: `tok=$(openssl rand -hex 24); CP_RUST_SERVER_BIN="$PWD/crates/target/debug/hangar-server" CP_PORT=<porta livre> CP_AUTH_TOKEN=$tok CP_LAN_BIND_IP=127.0.0.1 ./scripts/hangar-server-command`. Entre na tela com esse token;
   - front: `HANGAR_BACKEND=http://127.0.0.1:<porta> npm --prefix frontend run dev`, para o front falar com o servidor que você subiu e não com o instalado;
   - celular: o passo "Para testar" de `mobile/README.md`.
2. Abra no navegador da sessão (`browser_open` ou `hangar-preview open <url>`) e passe pela parte que mudou como o usuário faria.
3. Provoque um caso que deve falhar (entrada inválida, servidor fora do ar, sem permissão) e confira a resposta.
4. Mudança visual: prove antes e depois na mesma tela com a skill `provar-tela`.
5. Ao terminar, derrube o que subiu.

Pronto quando: a parte alterada foi usada de verdade, o caso de falha se comportou e o relato traz a evidência (print pelo caminho absoluto ou a saída), dizendo que os testes automatizados não rodaram.
