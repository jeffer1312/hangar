# hangar — Design System

Escopo: o app do computador (`desktop-native/`) e o do celular (`mobile/`).

## Organização da tela

Cada componente organiza o conteúdo de acordo com o espaço disponível e as opções em uso.
Por exemplo, uma barra lateral separa o nome da sessão dos indicadores em qualquer tema que a exiba.
Um tema que usa abas inferiores conserva as abas nessa posição. O painel de contexto, o rodapé
da conversa e as perguntas seguem a mesma hierarquia onde aparecerem, com as cores, fontes e
escala do tema e das preferências da pessoa.

## Clássico

No computador, [classic.json](crates/hangar-themes/builtin/classic.json) define as cores e
[`theme.rs`](desktop-native/src/theme.rs) resolve o tema ativo. No celular,
[`paleta.ts`](mobile/src/theme/paleta.ts) aplica as cores à base de
[`theme.ts`](packages/core/src/theme.ts). A escolha de claro, escuro ou automático é independente da paleta.
Os demais temas mantêm seus próprios estilos.

| Uso | Claro | Escuro |
| --- | --- | --- |
| Conversa | `#fdfcfc` | `#111114` |
| Laterais | `#f0eff1` | `#1d1d22` |
| Balão da pessoa | `#eae9ef` | `#29292f` |
| Texto principal | `#1c1b21` | `#f2f1f5` |
| Texto secundário | `#46454f` | `#c5c3cc` |
| Detalhes | `#595761` | `#aaa8b4` |
| Seleção | `#e2e2f9` | `#303049` |
| Ação preenchida | `#5256c2` | `#a1a5fb` |
| Letra sobre a ação | `#fdfdfe` | `#17172b` |
| Índigo para texto | `#4a50b9` | `#b8baff` |

O texto do corpo e os detalhes precisam de contraste de pelo menos 4,5:1 sobre o fundo em que
aparecem, inclusive quando a linha está selecionada. Para controles e foco, o mínimo é 3:1.
Use a cor de detalhes para reduzir a ênfase de informações como “Sem mudanças”. Baixar a opacidade
da linha inteira também enfraquece o texto que já era discreto.

## Leitura e resposta

A pergunta tem mais peso que as alternativas. A letra identifica cada opção, e a recomendação só
aparece quando indicada no próprio texto. Uma pergunta antiga continua legível sem voltar a pedir
resposta. A apresentação preserva o Markdown original para cópia e citação. Mesmo quando o formato
exige a apresentação comum, os botões continuam disponíveis nas perguntas que já aceitavam resposta.

## Typography
- Mono for cwd, code, terminal and numeric badges.
- Scale: `--text-xs` .75 · `--text-sm` .875 · `--text-base` 1 · `--text-lg` 1.125 · `--text-xl` 1.25rem.
- Reading measure: assistant prose historically capped at 80ch; per product decision the desktop
  chat now uses the full message column (`min(1600px, 96vw)`) — text is allowed to run wide there.

## Spacing & radius
- 8pt grid: `--space-1..10` (4→40px). Vary padding for rhythm; don't pad everything equally.
- Radius: sm 6 · md 12 · lg 18 · xl 24 · full. Bubbles use asymmetric radii.

## Elevation / glass
Glass only on chrome (navbar, composer, sidebar). Do not add glass to content surfaces.

## Motion
Default is ease-out; the spring with light overshoot is a deliberate exception — the
"Respiração" motion family (message entering, sheet rising, queued→accepted). Keep it scoped
to that family; don't spread bounce to new UI. Loops stop with reduced
motion. Never animate layout props.

## Bans (inherited from impeccable, enforced here)
No gradient text, no colored side-stripe borders, no decorative glass, no em dashes in UI copy,
no hero-metric template, no modal-as-first-thought (prefer inline / side panel).
