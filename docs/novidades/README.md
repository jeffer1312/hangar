# Novidades

Toda mudança que a pessoa vê no app ganha **um arquivo aqui**, no mesmo commit. A tela de
atualização do app nativo e do Expo anuncia, antes de atualizar e depois, as novidades que a
versão nova traz e que a máquina ainda não tem. Quem lê os arquivos é a rota
`GET /api/update/notes` (`crates/hangar-server/src/update_notes/`).

## Formato

```markdown
---
titulo: Histórico do que você digitou
tipo: novo
onde: desktop
experimente: Com a caixa de mensagem vazia, aperte ↑.
animacao: historico-compositor
---

A seta ↑ na caixa de mensagem traz de volta as mensagens que você já mandou nesta conversa.
```

O nome do arquivo é `<data>-<nome>.md` (ex.: `2026-10-26-historico-do-compositor.md`); sem o
`.md`, ele é o id da novidade, e a data dele é a que a tela Atualizações mostra. O corpo é o texto do
cartão, Markdown curto.

**O primeiro parágrafo do corpo é o resumo** (até a primeira linha em branco): é o que a lista da
tela Atualizações mostra. Texto depois dele, uma `animacao` que o app conhece ou um `video` fazem a linha
abrir uma página própria com o texto todo. Novidade de um parágrafo só, sem animação nem vídeo, fica só na lista.

| Campo | Para que serve |
|---|---|
| `titulo` | Obrigatório. Sem ele o arquivo é ignorado. |
| `tipo` | `novo`, `melhoria` ou `correcao`. Outro valor: arquivo ignorado. A tela mostra nessa ordem. |
| `onde` | `desktop`, `celular` ou `todos`. Outro valor: arquivo ignorado. |
| `sistema` | Opcional. O sistema da máquina que atualiza: `linux`, `windows` e/ou `macos`, separados por vírgula ou espaço (`sistema: linux, macos`). Sem o campo, vale para todos. Nome desconhecido: arquivo ignorado. |
| `experimente` | Opcional. Uma frase dizendo como testar agora. |
| `animacao` | Opcional. Nome de um roteiro animado que os apps conhecem. Nome que o app não conhece vira cartão só com texto. `correcao` nunca tem animação: o campo é descartado. |
| `video`, `previa`, `capa`, `duracao` | Opcionais, e só valem os quatro juntos. `video` é o MP4 com som, `previa` o trecho curto sem som que toca em laço no cartão, `capa` a imagem parada (vale com "reduzir movimento") e `duracao` o tempo que a pílula mostra (`1:23`). Os três arquivos ficam no site, em `https://hangar.dev.br/...` (`site/media/tutorials/` vira `https://hangar.dev.br/assets/media/tutorials/`); faltando um campo, endereço fora do site ou duração em outro formato, o cartão sai sem vídeo. O clique abre o vídeo no player do próprio app. `correcao` nunca tem vídeo. |
| `app` | Opcional. Nível de app (1 a 99) que o cartão precisa para aparecer inteiro: novidade que depende de peça nova nos apps (animação, tipo de cartão) sobe o `NEWS_APP_LEVEL` em `packages/core/src/api.ts` e em `desktop-native/src/update/confirm.rs` e põe o valor novo aqui. O servidor guarda a novidade para o aparelho cujo app continua abaixo do nível e entrega quando o app atualizado lê; sem isso o app antigo mostraria o cartão incompleto e marcaria visto. São no máximo 50 guardadas por aparelho: passando disso, a mais antiga é descartada e não aparece mais. Com `video` o nível é pelo menos 1. Outro valor (`0`, texto, acima de 99): arquivo ignorado. |
| `ancora` | Opcional. Id de uma peça da tela do app nativo (lista em `desktop-native/src/tour/anchors.rs`); com ele, o modal oferece "Mostrar no app", que aponta a peça com um balão. Id desconhecido: o teste do nativo falha. O Expo ignora. |
| `requer` | Opcional. Recurso de uso específico sem o qual a novidade não aparece: `bancada` (sai como `"requires": "bench"`). O servidor tira a novidade de `/api/news`, `/api/manual`, `/api/update/arrived` e `/api/update/notes` enquanto o recurso não tem uso nele (para a bancada, o `available` do evento `bench`). Outro valor: arquivo ignorado. |
| `manual` | Opcional. Id de um artigo de `docs/manual/` (o nome do arquivo sem `.md`). Vira o botão "Ler no manual" e põe a novidade em "Mudou recentemente" no artigo. Artigo que não existe: o botão não aparece. |

## Quando o portão cobra

O portão do PR (`scripts/check-novidade.sh`, passo `novidade` do `gate.yml`) falha quando o PR muda
`desktop-native/src`, `mobile/src`, `mobile/app` ou `messages/*.json` (fora arquivos de teste), ou traz um commit `feat` em qualquer pasta, sem um
arquivo novo aqui. Recurso novo com peça própria na tela do nativo também ganha uma dica do tour
(`desktop-native/src/tour/steps.rs`); a skill `hangar-novidade` faz as duas coisas.

## Mudança sem novidade

Se a pessoa não percebe nada (refatoração, teste, texto interno), a mensagem do commit leva a linha
`HANGAR_SEM_NOVIDADE: <motivo>`; ela vale só para aquele commit. Conserto que a pessoa nota é `correcao`, não escape.
