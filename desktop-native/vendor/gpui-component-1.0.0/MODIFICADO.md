# Cópia modificada do gpui-component 1.0.0

Origem: crate `gpui-component` 1.0.0 do crates.io (repositório `longbridge/gpui-kit`), checksum `9f7120d6584a1008974c4cd47085dc7e3a418db22dc499fa2fac062961300339`, licença Apache-2.0 (`LICENSE-APACHE`). Entra pelo `[patch.crates-io]` de `desktop-native/Cargo.toml`.

- `src/menu/popup_menu.rs`: `PopupMenuAppearance` oferece refinamentos da superfície, lista, linhas e separadores, altura de linha e renderizadores de título e tecla. Só se aplica por `PopupMenu::appearance`; sem opt-in, permanece o desenho original. Foco, teclado, seleção, submenu, dispensa e acessibilidade permanecem no kit.
- `PopupMenu::replace_item`: substitui uma linha sem reconstruir irmãos ou zerar a seleção; índice inexistente retorna `false`. Permite atualizar silenciamento sem fechar o submenu de branches.
- `src/menu/mod.rs`: exporta `PopupMenuAppearance`.
- A verificação de teclado e atualização com submenu aberto é feita na prova real do app. Os testes originais do crate foram preservados; o crate copiado não faz parte do workspace de testes do app.
- Na 0.7.0 o `popup_menu.rs` do kit não mudou; as correções de vazamento (#3224, #3267, #3279) ficaram em
  `context_menu.rs`, `dropdown_menu.rs` e no `Popover` do gpui-base. Os acréscimos acima não guardam entidade nem
  inscrição: os renderizadores ficam dentro do próprio `PopupMenu`.

- `src/text/style.rs` e `src/text/compat.rs`: `inline_code_font_family` opcional no estilo,
  repassada ao gpui-base (`resolve_component_style`, junto do `with_heading` que a 0.7.0 passou a usar) e incluída
  no `PartialEq`. Sem escolha local, preserva o tema.
  Motivo: as prévias de Nova sessão mantêm a fonte antiga ao mudar a fonte global de código.

- `src/dialog/dialog.rs`: `background_painter` opcional pinta o fundo após o layout e antes
  do conteúdo, cobrindo todo o cartão. Na 0.7.0 o cartão fica dentro do `Positioner::corner` do gpui-base e o
  pintor continua como primeiro filho do cartão. Sem opt-in, o fundo original permanece. Motivo:
  permitir vidro desfocado no diálogo do app sem alterar o comportamento do kit.

- `src/dialog/dialog.rs`: `Dialog::offset` desloca o diálogo do lugar em que ele ficaria, centrado ou no topo, e a
  margem da janela continua valendo. Sem chamada, o deslocamento é zero. Motivo: arrastar o diálogo da Nova sessão
  pelo título.

- `src/theme/mod.rs`: `Theme::input_fill` opcional, o fundo dos campos de texto no modo escuro. `None` mantém a mistura
  da borda do campo que o kit usa. Motivo: o tema do app escolhe o fundo dos campos sem o bloco cinza do kit.

- `src/popover.rs` e `src/menu/popup_menu.rs`: global opcional `PopupSurface` com um pintor do app. Com ele,
  `dropdown_popup` (Select, Combobox, DatePicker) e o `PopupMenu` tiram o próprio fundo e a sombra, e o pintor roda
  sob o conteúdo, na camada da superfície. Sem o global, o desenho original permanece. Motivo: vidro desfocado e a
  superfície dos popovers do app nos menus e listas do kit, sem mexer em cada tela que os usa.

- `src/popover.rs` (`dropdown_popup`), `src/menu/context_menu.rs` e `src/dialog/dialog.rs`: entradas com os tempos do
  catálogo de movimento do Zeron que o app usa (`desktop-native/src/motion.rs`): listas suspensas e menus de contexto no
  `menu-in` (140 ms `ease`, 2 px acima e opacidade de 30%), diálogos no `dialog-in` (180 ms `ease`, subindo 2 px enquanto
  aparecem, no lugar da descida desde o topo). Motivo: um só movimento em todos os popovers e diálogos do app.
  Na 0.7.0: o menu de contexto passou a ser montado no `DeferredMenu::build_menu` (só quando é desenhado) e a entrada
  foi para lá; no diálogo, a subida de 2 px vai na animação `slide-down` do `Positioner`, que substituiu o `top` do
  cartão. Na 1.0.0 o `build_menu` tem duas versões (com e sem `gpui-fast`) que montam o menu em `DeferredMenu::menu`;
  a entrada foi para lá e vale nas duas.

- `src/root.rs` e `src/window_ext.rs`: `WindowExt::is_dialog_open(id)` diz se o diálogo do `DialogId` segue aberto (o que
  está na animação de saída não está). Motivo: o "O que chegou para você" fecha sozinho depois de um tempo parado e
  precisa saber se a pessoa já o fechou. O id vem do `open_dialog` do kit e o fechamento pelo `close_dialog_by_id` do kit.

## Na atualização 0.9.1 → 1.0.0

- Descartados: `WindowExt::open_dialog_with_id` (o `open_dialog` do kit devolve o `DialogId`, que agora mora em
  `dialog::DialogId`; saiu também o `pub use root::DialogId`), o nosso `close_dialog_by_id` (o kit passou a ter um, sem
  o `bool` de retorno, e passa o foco de volta ao diálogo de cima sempre, não só quando ele veio do que sai),
  `Button::aria_selected` (o kit tem o mesmo método) e o `Role::Dialog` no invólucro do diálogo (o host do gpui-base já
  é o nó de diálogo e no 1.0 leva o título como nome; o papel no invólucro criava um segundo nó de diálogo, sem nome).
- Adaptados: a linha de título do `PopupMenu` com `label_renderer` segue `presentational` como no kit, e a sem ele ganhou
  o `flex_row_dir`; `appearance` entra no construtor novo `with_focus_handle`; a entrada do menu de contexto foi para
  `DeferredMenu::menu`; o nome do `Button` pela dica ficou só o caso dos filhos.

- `src/notification.rs`: o aviso Info leva um ponto com halo no lugar do ícone, o texto sob título é mais claro e o X está sempre à vista (o do
  kit só aparece com o mouse em cima). Motivo: visual pedido pelo dono. Sucesso, atenção e erro mantêm o ícone do kit, para o tipo
  não depender só da cor.

Ao atualizar gpui-kit, reaplicar na nova versão com `vendor/rebase.sh` (ver `vendor/PATCHES.md`) ou remover esta cópia
quando a API equivalente existir no kit.

Os testes que montam `KeyDownEvent` passam `physical_digit: None`, o campo nosso do `gpui` vendorizado. Na 1.0.0 entram
também os testes novos do kit: `accordion.rs`, `alert.rs`, `rating.rs`, `scroll/scrollable.rs`, `stepper/tests.rs`, o
segundo de `button/button.rs` e o segundo de `questionnaire/components.rs`.

Acessibilidade do `Button`: botão com `selected` anuncia selecionado (um `aria_selected` explícito vence). Sem rótulo,
`accessibility_label` nem filhos, o nome é a dica (isso o kit já faz); com filhos e sem rótulo, o nome vem do texto de
dentro e a dica fica como descrição.

- `src/text/mod.rs`: `component_code_block_highlighter` normaliza o nome da linguagem para o canônico do `LanguageRegistry`
  (colapsando aliases como `rs`→`rust`, `ts`→`typescript`, `sh`/`shell`/`zsh`→`bash`, etc.), evita guardar highlighters
  para linguagens sem parser e aplica teto LRU (`MAX_CACHED_HIGHLIGHTERS = 8`) no `thread_local! HIGHLIGHTERS`. Motivo:
  evitar duplicação de parsers e retenção ilimitada de árvores/ropes em memória por aliases de blocos de código.

- `menu/popup_menu.rs`: `PopupMenuAppearance::fit_window`. Na 1.0 o kit rola sozinho todo menu com mais de 20 itens, com
  teto de metade da janela; com a opção, o teto padrão vira a altura da janela menos as margens do posicionador, e o
  menu que cabe abre inteiro (e sobe para caber) como na 0.9.1.

- `src/input/input.rs` e `src/input/textarea.rs`: `InputColors` com `Input::colors` e `Textarea::colors` dizem texto, texto apagado, cursor e
  seleção. Sem opt-in, valem as do tema. Motivo: o quadro do Assistente pode ser claro num app escuro, e o campo saía com letra clara em
  fundo claro.
