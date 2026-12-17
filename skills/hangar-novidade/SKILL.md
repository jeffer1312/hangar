---
name: hangar-novidade
description: |
  Novidade da atualização do Hangar (`docs/novidades/`), animação com componentes reais e dica do
  tour. Use quando o hook de `gh pr create` ou o CI acusar "sem novidade", ao pedir novidade ou
  dica do tour, ou antes de abrir PR que altere `desktop-native/`, `mobile/`, `messages/` ou traga
  commit `feat` em qualquer pasta. Não usar para passo de atualização da máquina
  (`docs/atualizacoes/`).
---

# Novidade da atualização

A novidade aparece em "Atualizar?" e "O que chegou para você" para quem não é programador: escreva
o ganho do usuário, nunca commits, nomes de arquivo, funções ou siglas internas.

**Contrato de pronto para `tipo: novo`:** quatro entregas obrigatórias antes do PR (nenhuma
dispensável por build, fila, tempo ou novidade antiga sem animação — peça a vez na fila de build e
faça):
1. arquivo novo em `docs/novidades/` com `animacao:` (e `ancora:` quando houver peça na tela);
2. animação com os componentes reais em cada app de `onde` (passo 4);
3. dica do tour presa à peça nova, quando houver peça (passo 5);
4. print de cada animação (caminho absoluto na resposta) + texto da dica conferidos com o autor (passo 6).

Impedimento real (app não abre, componente inexistente) → informe o autor antes do PR.

## 1. Levantar o que mudou

```bash
git fetch -q origin main
git log --no-merges --format='%h %s' origin/main..HEAD
git diff --stat origin/main...HEAD -- desktop-native/src mobile/src mobile/app messages
git log --no-merges --format='%h %s' origin/main..HEAD | grep -E ' feat(\(|!|:)'
```

`scripts/check-novidade.sh` falha quando há mudança nesses caminhos (fora testes) ou commit `feat`
em qualquer pasta (servidor incluído) sem arquivo novo em `docs/novidades/`. Recurso do servidor
que a pessoa percebe na conversa ou na lista também ganha novidade. Leia o diff das telas até
entender o que a pessoa passa a ver ou fazer.

## 2. Classificar

Um arquivo por mudança percebida; apenas correções pequenas do mesmo PR se agrupam num arquivo.

| Mudança | `tipo` | Animação |
|---|---|---|
| Recurso novo visível ao usuário | `novo` | **obrigatória** em cada app de `onde` |
| Melhoria em algo existente | `melhoria` | só se mudar movimento ou layout |
| Defeito perceptível corrigido (travava, sumia, dava erro) | `correcao` | nunca |
| Refatoração, teste ou ajuste imperceptível | — | nada |

- **Ajuste imperceptível:** não crie arquivo; instrua o autor a incluir `HANGAR_SEM_NOVIDADE: <motivo>`
  na mensagem de cada commit que mexe na tela (vale só para o commit que o traz; nunca use para
  correção perceptível) e pare aqui.
- **`onde`:** `desktop` (só `desktop-native/`), `celular` (só `mobile/`) ou `todos` (ambos).
  Outro valor faz a rota descartar o arquivo sem aviso.
- **`sistema`:** omita se valer para todos; senão liste os sistemas (`linux`, `windows`, `macos`,
  separados por vírgula) conforme o diff (`#[cfg(windows)]`, `install.ps1`, D-Bus, `launchd`).

## 3. Escrever `docs/novidades/<AAAA-MM-DD>-<nome>.md`

Siga `docs/novidades/README.md`: data de hoje, `<nome>` curto em kebab-case (`id` = nome sem `.md`;
omita `id:` do frontmatter).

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

- `titulo`: benefício para o usuário (nunca nome técnico).
- Corpo: 1–3 frases em português do dia a dia. O 1º parágrafo é o resumo na lista de Atualizações e
  sozinho diz o ganho; parágrafos seguintes (após linha em branco) ou animação abrem a página toda.
- Demais campos: `manual` (id em `docs/manual/` sem `.md` → "Ler no manual"), `experimente` (ação
  concreta), `animacao` (passo 4; obrigatório em `novo`, nunca em `correcao`), `ancora` (quando a
  novidade mora numa peça do nativo, id de `desktop-native/src/tour/anchors.rs` → "Mostrar no app"),
  `app` (quando o cartão depende de peça nova nos apps — animação nova, tipo de cartão novo: suba o
  `NEWS_APP_LEVEL` em `packages/core/src/api.ts` e em `desktop-native/src/update/confirm.rs` no mesmo
  PR e ponha o valor novo aqui; sem isso o app antigo mostra o cartão incompleto e a novidade some
  para ele. `video` já conta como nível 1).

## 4. Animação (obrigatória em `novo`)

Use o mesmo nome nos apps de `onde`:

- **Nativo (`desktop` / `todos`):** leia `desktop-native/src/news/mod.rs` (`animation(name)` e
  preview) e use `desktop-native/src/news/composer_history.rs` como modelo. Chame as mesmas funções
  de vista da tela real (se estiverem presas num `render_*` grande, extraia funções com dados
  simples reutilizadas pela tela real sem mudar aparência/comportamento). Ciclo curto (~6 s) em
  loop, quadro pedido só enquanto visível, `reduce_motion` = quadro parado explicativo, miniatura
  só leitura e sem foco; registre em `animation(name)`.
- **Expo (`celular` / `todos`):** registre em `mobile/src/features/updates/animations.ts`, use
  componentes reais (ex.: `ComposerBox`, `ComposerInput`, `ComposerActions` de
  `mobile/src/chat/ComposerField.tsx`), anime na thread de UI com `react-native-reanimated`, pare
  fora da tela e respeite `reduceMotion`.
- Todo texto dentro da animação vem de `m.<chave>()` com chaves em `messages/pt.json` e
  `messages/en.json` no mesmo commit.

## 5. Dica do tour (obrigatória em `novo` com peça nova)

Aponta a peça uma vez, também para quem já viu o tour (pule se for só comportamento sem peça
própria: botão, aba, ícone, menu, faixa).

- **Nativo:**
  1. Adicione o id em `desktop-native/src/tour/anchors.rs` (constante + `ALL`), envolva a peça real
     com `popup::anchor(el, crate::tour::anchors::<ID>)` e coloque o mesmo id em `ancora:`.
  2. Adicione a dica em `TIPS` de `desktop-native/src/tour/steps.rs` (atualize o tamanho do array):
     `sighted` (ao surgir na tela; padrão) ou `called` (peça sempre visível que só faz sentido após
     uma ação). `TOUR` só para fluxo essencial de 1º uso (exige `TourEvent`, `Need` e acordo do
     autor; na dúvida, dica).
  3. Adicione `native_tour_tip_<id>_title` (ganho curto) e `native_tour_tip_<id>_body` (1 frase:
     função ou atalho, sem jargão) em `messages/pt.json` e `messages/en.json`.
  - O teste `every_anchor_has_a_tour_step_or_a_tip` falha se a âncora ficar sem passo nem dica.
  - Para inspecionar a dica, use um ambiente/HOME isolado — nunca abra o app conectado ao servidor
    do dono (`/api/tour-progress` marca como visto sem desfazer e a dica some para ele antes do
    lançamento).
- **Expo (`celular` / `todos`):** a peça chama `useTourAnchor(<id>)` (de
  `mobile/src/features/tour/TourAnchor.tsx`), a dica entra em `MOBILE_TIPS`
  (`packages/core/src/tour.ts`) e o texto em `tourText` (`TourBalloon.tsx`), com chaves
  `mobile_tour_*` em `messages/pt.json` e `en.json`.

## 6. Conferir com o autor (obrigatório em `novo`)

1. **Nativo:** compile em debug (`scripts/cargo-pinned build --manifest-path desktop-native/Cargo.toml`),
   abra com `HANGAR_NATIVE_PREVIEW=<nome>` (ou `update-confirm` / `whats-new`; não existe em
   release) e tire print, citando o caminho absoluto do PNG.
2. **Expo:** abra a folha de atualização no emulador e tire print do cartão.
3. Mostre ao autor e ajuste o que ele pedir.

O que a máquina precisa rodar na atualização vai em `docs/atualizacoes/`.
