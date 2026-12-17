# Gerador de casos da bancada

`hangar-server bench gen` vasculha o histórico de um clone git e transforma mudanças que alteraram teste e código
juntos em casos no formato de [formato.md](formato.md). Os casos saem como **rascunho** em `<suíte>/drafts/<id>/`;
a revisão humana aprova (vão para `cases/`) ou descarta. Funciona com qualquer clone local, sem depender de GitHub
ou GitLab: o gerador lê a linha principal (`git log --first-parent`), e cada commit dela é uma mudança, com o 1º pai
como partida e o próprio commit como solução. Isso cobre merge, squash e PR/MR; num rebase, só o commit que tem teste
e código juntos vira caso.

```
hangar-server bench gen scan --suite <dir> --repo <nome>=<clone> [--since <data>] [--until <data>] [--json]
hangar-server bench gen draft --suite <dir> --repo <nome>=<clone> (--commits a,b | --limit N) [--since …] [--until …]
hangar-server bench gen interface <rascunho> --repo <nome>=<clone> --competitor <id> [--competitors-file <f>] [--yes]
hangar-server bench gen list --suite <dir>
hangar-server bench gen approve <rascunho> --repo <nome>=<clone> [--category back|front]
hangar-server bench gen discard <rascunho> [--reason <texto>]
```

1. **scan** lista os candidatos e o motivo de cada descarte. Avisa quando `origin/<branch>` está à frente da ponta
   local (rode `git fetch`).
2. **draft** monta e valida um rascunho por vez. Só fica o que passa: os testes falham na partida e passam na solução,
   e duas rodadas seguidas na mesma cópia da solução dão os mesmos ids e resultados (o que muda entre elas sai, com
   aviso). Famílias parametrizadas viram curinga como no `case check --validate` (ver formato.md). Quando ids da
   solução não aparecem na partida (erro de coleta: o arquivo de teste antigo passa a importar o que a tarefa cria e
   não carrega) e algum arquivo de teste já existia na partida, o gerador roda de novo a cópia da partida com os testes
   como eram antes da tarefa; o teste que passava nela já
   existia e entra em `passing`, não em `new`. O `approve` e o `case check --validate` seguem a mesma regra.
3. **interface** escreve o `interface.md` por uma sessão do Hangar, aberta como a bancada abre um competidor (o
   servidor precisa estar no ar). A sessão trabalha numa cópia da partida com o pedido (`prompt.md`), os testes
   escondidos e o diff da solução ao lado e só devolve o texto: uma linha `arquivo: assinatura` por export, função,
   classe, componente, rota ou tipo que os testes usam e o pedido não nomeia. O gerador recusa a resposta com linha
   fora desse formato, prosa no lugar da assinatura ou texto entre aspas dos testes escondidos, e a mensagem diz a
   linha ou o texto; rode de novo ou escreva à mão. Do texto dos testes ficam de fora o curto (menos de 3
   caracteres), caminho sem espaço (import, rota), lista de nomes de parâmetro e palavra que os testes também usam
   fora das aspas; nome ou campo que os testes só citam entre aspas (`spyOn`, `getattr`, chave de JSON) também recusa. Sem `--yes`, mostra a
   estimativa mínima de custo (tudo lido uma vez mais uma resposta típica, pela tabela de custos) e a média real das
   interfaces anteriores. O custo real fica no `draft.toml`.
4. **list** mostra os rascunhos, os avisos e o custo da interface. Revise `prompt.md`, `interface.md` e os avisos.
5. **approve** roda o `case check --validate` de novo e move o rascunho para `cases/<id>`, sem o `draft.toml`.
   **discard** apaga e lembra o commit em `drafts/discarded.toml`, para o `scan` não propô-lo de novo.

## generator.toml

Fica na pasta da suíte. Todo campo desconhecido é recusado, e o erro diz o campo.

```toml
format = 1
[repos.app]                                       # chave de [repos] do suite.toml
branch = "main"                                   # padrão "main"; "origin/main" lê o ramo remoto
helpers = ["**/conftest.py", "tests/fixtures/**"] # viram helpers/ (vão também para a cópia do agente)
ignore = ["docs/**", "**/*.md"]                   # fora da contagem de código e de linhas; continuam no solution.patch
max_files = 30                                    # padrão 30 (testes, auxiliares e código)
max_lines = 1500                                  # padrão 1500 (linhas somadas e tiradas, fora do ignore)
id_pattern = "Merge pull request #(\\d+)"        # 1º grupo vira o id do caso; sem casar, o SHA curto

[[repos.app.grade]]                               # um por conjunto de testes; mudança que cai em dois é descartada
tests = ["web/src/**/*.test.ts"]                  # viram hidden/
cwd = "web"                                       # opcional; o case.toml grava "cd web && …"
command = "npx vitest run --reporter=junit --outputFile={junit} {tests}"   # {tests}: escondidos relativos ao cwd
setup = ["npm ci"]                                # roda na raiz do repositório
category = "front"                                # opcional; senão, pelos globs de [category]
family = "^(.*?) \\d+$"                           # opcional: 1º grupo = começo comum das variantes (it.each)
timeout_s = 900                                   # opcional: grade.timeout_s do caso
agent_timeout_s = 1800                            # opcional

[repos.app.category]
front = ["web/**"]
back = ["api/**"]

[repos.app.statement]                             # sem command, o enunciado é a mensagem do commit
command = "./enunciado.sh"                        # roda na pasta da suíte; a saída padrão é o prompt.md
timeout_s = 120
```

- Globs: `**/` atravessa pastas, `*` e `?` não, `{a,b}` alterna; o glob casa com o caminho inteiro.
- `{tests}` entra sem aspas, para o caso valer no `sh` e no `cmd`: caminho de teste com espaço ou caractere de shell
  descarta a mudança.
- **Enunciado:** o comando recebe `BENCH_REPO_DIR`, `BENCH_COMMIT` (solução), `BENCH_START` (partida), `BENCH_REF`
  (o grupo do `id_pattern`, como o número do PR ou a chave do ticket), `BENCH_MESSAGE` e `BENCH_CASE_ID`. Código
  diferente de 0, prazo estourado ou saída vazia descartam a mudança com o motivo. O comando devolve o pedido
  (descrição e critério de pronto), nunca o texto que descreve a solução pronta (resumo pós-merge, changelog); o
  `forbidden_in_prompt` do `suite.toml` barra o que escapar. Exemplo para o GitHub, com o `gh` autenticado:

  ```sh
  #!/bin/sh
  # O número do PR vem do id_pattern; o pedido é a issue que o PR fecha.
  issue=$(gh pr view "$BENCH_REF" --json closingIssuesReferences -q '.closingIssuesReferences[0].number')
  [ -n "$issue" ] && gh issue view "$issue" --json title,body -q '"# " + .title + "\n\n" + .body'
  ```

## Descartes do scan

Sem teste ou sem código; acima de `max_files` ou `max_lines`; fora do período; testes de dois comandos de nota;
merge invertido (o `git pull` na própria linha principal, "Merge branch 'main' of …", ou o 2º pai já na linha
principal); merge com mais de dois pais; teste ou auxiliar apagado ou renomeado; teste ou auxiliar que é link
simbólico; submódulo; arquivo no Git LFS; caminho de teste com caractere de shell; commit já em `cases/`, `drafts/`
ou `drafts/discarded.toml`.

Avisos, que não descartam: mudança em manifesto ou lockfile (o agente terá de acertá-lo, senão o `setup` da nota
falha), auxiliares mudados (vão para a cópia do agente; confira se não entregam a solução), mudança revertida depois,
e, no `draft`, testes antigos que sumiram da partida por erro de coleta e foram para `passing` (confira se a tarefa
não mudou o que eles conferem), a nota com os testes de antes da tarefa que falhou (aí testes antigos podem ter
virado novos) e testes que não passam com a solução.

## draft.toml

`format`, `commit`, `start`, `reference`, `subject`, `date`, as contagens `new` e `passing`, os `warnings`, os
ids tirados por instabilidade (`unstable`, que o `approve` não cobra) e, depois da `interface`, `[interface]` com
`competitor`, `model` e `cost_usd`. A categoria fica no `case.toml`.

Sem `--since`, o `scan` lê a linha principal inteira (um `git diff` por commit); em histórico grande, dê o período.
Com `statement` sem `command`, o enunciado é a mensagem do commit sem a linha "Merge pull request … from …", e o
rascunho ganha um aviso para conferir se ela não descreve a solução.
