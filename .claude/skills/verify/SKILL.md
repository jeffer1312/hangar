---
name: verify
description: Prova de uma mudança no hangar pelo uso real (servidor, front, desktop ou celular) antes de dizer que terminou. Use ao concluir uma alteração no hangar ou quando pedirem para verificar, rodar ou provar a mudança.
---

# Verificar uma mudança no hangar

A prova é o uso real, como manda o `AGENTS.md` ("A verificação da tarefa é o uso real"). Teste automatizado só roda quando o usuário pede.

1. Suba só o que a mudança toca, da raiz do checkout, em segundo plano, e confira que respondeu:
   - servidor: `scripts/cargo-pinned build -p hangar-server` (um build por vez na máquina). O Hangar instalado já ocupa a 8765 e o `hangar-server-command` prefere o binário instalado, então suba o recém-compilado numa porta livre e guarde o token: `tok=$(openssl rand -hex 24); CP_RUST_SERVER_BIN="$PWD/crates/target/debug/hangar-server" CP_PORT=<porta livre> CP_AUTH_TOKEN=$tok CP_LAN_BIND_IP=127.0.0.1 ./scripts/hangar-server-command`. Entre na tela com esse token;
   - front: `HANGAR_BACKEND=http://127.0.0.1:<porta> npm --prefix frontend run dev`, para o front falar com o servidor que você subiu e não com o instalado;
   - celular: o passo "Para testar" de `mobile/README.md`.
2. Abra no navegador da sessão (`browser_open` ou `hangar-preview open <url>`) e passe pela parte que mudou como o usuário faria.
3. Provoque um caso que deve falhar (entrada inválida, servidor fora do ar, sem permissão) e confira a resposta.
4. Mudança visual: prove antes e depois na mesma tela com a skill `provar-tela`.
5. Ao terminar, derrube o que subiu.

Pronto quando: a parte alterada foi usada de verdade, o caso de falha se comportou e o relato traz a evidência (print pelo caminho absoluto ou a saída), dizendo que os testes automatizados não rodaram.
