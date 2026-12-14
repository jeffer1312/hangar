# Cópia modificada do gpui-base 1.0.0

Origem: crate `gpui-base` 1.0.0 do crates.io (repositório `longbridge/gpui-kit`), checksum `4c7a05a747520b5773fdb405b8b22aec17148831864905274dae850125d58783`, licença Apache-2.0 (`LICENSE-APACHE`).
O kit 1.0 roda sobre o `gpui` oficial 0.3.0 (também vendorizado), no lugar do `gpui-pre`.
Entra no build por `[patch.crates-io]` em `desktop-native/Cargo.toml`.

Mudanças, todas marcadas com "Modified for Hangar":

1. `src/text/style.rs` e `src/text/node.rs`: dois campos novos no `TextViewStyle`, **desligados por padrão**
   (`None`), então toda view que não os liga continua com o desenho do kit.
   - `with_list_marker_width`: a lista aninhada e o parágrafo de continuação recuam essa largura, para acompanhar a
     coluna fixa que o app dá ao marcador por `with_list_style`.
   - `with_code_language_band`: o bloco de código ganha uma faixa no topo com a linguagem (ou o rótulo dado,
     quando a cerca não nomeia nenhuma) e as ações do bloco à direita, em vez de no canto sobre o código
     (`CodeBlock::render`). O código dentro da faixa mantém os destaques de trecho e o `reveal` do kit.
   - Testes: os campos entram no `PartialEq` e nascem `None` (testes do `style.rs`).

   Motivo: o kit não tem gancho para o recuo da lista nem para a faixa de linguagem; só o estilo da conversa do app
   liga os dois.

2. `src/text/style.rs` e `src/text/node.rs`: `inline_code_font_family`, opcional e desligada
   por padrão, permite que uma view preserve a fonte dos trechos de código quando o tema muda.
   O campo participa do `PartialEq` (e por isso invalida o cache de texto do parágrafo) e da medição dos mesmos
   trechos que desenha, porque todos passam por `mark_highlight`.
   Motivo: as prévias de Nova sessão mantêm sua tipografia própria.

3. `src/text/node.rs` e `src/scrollable_mask.rs`: tabela com rolagem (`overflow.x = Scroll`) encolhe cada coluna
   até a maior palavra dela (`measure_table_columns` devolve também essa largura), com teto de 160 px, em vez do
   piso do kit (metade do conteúdo, de 160 a 480 px); e o `horizontal_scroll_area` ganha a barra horizontal sempre
   visível quando há o que rolar. Teste: `scroll_table_of_prose_fits_the_frame` (`text_view.rs`).
   Motivo: tabela de prosa de 4 colunas passava da coluna do chat (880 px) e a última coluna ficava cortada, sem
   barra que mostrasse que dava para rolar.

4. `src/text/document.rs`: no modo rolável, cada bloco entra no `gpui::list` dentro de um `div` sem estilo.
   Motivo: a lista mede cada item como raiz de layout, e a raiz perde a própria margem; sem o invólucro, o `mt`/`mb`
   que o app dá ao título (`with_heading`) não ocupava espaço, e o fio embaixo do título do leitor de documentos
   encostava no parágrafo seguinte. Estilo sem margem desenha igual.

5. `src/text/format/markdown.rs`, `src/text/node.rs` e `src/text/utils.rs`: lista numerada cujos números digitados
   sempre crescem (`1. 3. 7.`) mostra esses números, em vez de início + posição, em dígitos também na sublista. `BlockNode::ListItem` ganha
   `value` (lido da fonte na posição do item por `list_item_number`), e `ordered_list_ordinal`/`list_item_prefix`
   recebem esse número; a tela, a cópia da seleção e o `to_markdown` passam pela mesma função. Lista com número
   repetido ou fora de ordem (`1. 1. 1.`, `1. 1. 2.`) segue a contagem do CommonMark; o parser HTML não lê
   `<li value>`. Testes: `ordered_list_keeps_the_typed_numbers_only_when_they_grow` (`markdown.rs`) e
   `test_list_item_prefix` (`utils.rs`).
   Motivo: quem responde perguntas por número (`1. … 3. … 7. …`) via a bolha renumerar para 1, 2, 3.

Removido na 0.7.0: o conserto de `src/text_selection.rs` (participante de view `.cached` reusada varrido no fim do
quadro). O kit passou a resolver isso com o `RenderedMarker` guardado no estado do elemento
(`text_selection.rs:206-245`), então o arquivo voltou ao original.

Ao subir a versão do gpui-kit, reaplicar estas mudanças na versão nova, ou remover a cópia se o kit já trouxer o conserto.

Os testes que montam `KeyDownEvent` passam `physical_digit: None`, o campo novo da cópia de `gpui` (antes `gpui-pre`),
inclusive os que chegaram na 1.0 (`reveal_tab_focus.rs`, `tests/selection_focus.rs`, o segundo `press` de `button.rs`).

Acessibilidade: o parágrafo do markdown entregava o texto por `Window::a11y_text` em `text/inline_flow.rs`; descartado na
1.0.0, porque o `TextView` do kit já expõe o texto como filhos do nó de documento e o leitor ouviria duas vezes.

Rolagem: `text/block_column.rs` guarda onde cada bloco de um documento sem rolagem própria fica e, a partir de oito
blocos, monta só os que estão dentro da máscara de conteúdo. Seleção, revelação, fade do texto chegando, `max_lines`,
mudança real de largura (>= 1 pixel físico) ou de escala e desvio de altura voltam a montar todos; diferenças menores
que 1 pixel físico entre a largura crua do Taffy e a largura arredondada dos bounds não marcam a coluna como `stale`
nem reescalam a altura.

- `src/text/inline_flow.rs` e `src/text/inline_object.rs`: o tamanho e a entrelinha medidos (que já trazem o deslocamento global do texto da cópia de `gpui`, `text_offset`) voltam ao estilo sem ele, por `gpui::without_text_offset`. Sem isso o deslocamento entrava duas vezes: o trecho era pintado maior que a medida, e o código na linha ficava por cima do texto vizinho.
- `src/text/inline.rs`: o tamanho fixo do código na linha (`with_inline_code_style` com `text_size`) recebe o deslocamento, para crescer junto com a prosa. `src/text/node.rs`: a tabela tira o deslocamento do tamanho do corpo antes de reduzi-lo e reaplicá-lo, senão ele entrava duas vezes e a tabela ficava maior que o corpo.
- `src/text/streaming.rs`, `src/text/state.rs`, `src/text/node.rs`, `src/text/markdown_ext.rs`, `src/text/text_view.rs` e `src/text/mod.rs`: parsing incremental por bloco estável (`TextViewState::set_streaming_text`, `find_stable_prefix` e `BlockScannerState`) com fallback conservador para parse completo quando há definições de referência/footnote ou fronteiras ambíguas, além de cache LRU global limitado em memória para syntax highlighting de `CodeBlock`. Motivo: durante o streaming de respostas extensas, fechamentos provisórios (`close_hanging`) e citações na cauda alteravam o final do texto e forçavam re-parse completo `O(N^2)` e re-highlight de todos os blocos anteriores.
- `src/text/inline.rs`: o link continua ouvindo a soltura do mouse mesmo quando havia texto selecionado no desenho anterior. O próprio evento consulta a seleção atual. Assim, o primeiro clique no link depois de copiar um trecho não aciona o botão que contém o texto.
- `src/text/range_highlight.rs` e `src/text/mod.rs`: `MarkdownHeading`, `RenderedText::headings` e `MarkdownExtensions::headings` dão os títulos do documento (nível, texto, posição na fonte e no texto renderizado, bloco), lidos pelo mesmo parser do renderizador.
- `src/text/text_view.rs`, `src/text/state.rs` e `src/text/node.rs`: `TextView::image_source_mapper` resolve só as imagens que o app reconhece; `None` mantém a resolução do kit. `NodeContext::add_ref` fica com a primeira definição de link repetida, como o CommonMark.

## Atualização 0.9.1 → 1.0.0

- Streaming incremental (`state.rs`): adaptado. O kit passou a registrar as notas de rodapé no próprio documento
  (`ParsedDocument::footnotes`, `parses_whole`) e a parsear inteiro o append de documento com nota. O campo nosso
  `NodeContext::has_footnote_defs` (e a contagem em `collect_definitions` do `markdown.rs`) saiu; o caminho incremental
  consulta `parses_whole()` do documento e da cauda. O parse completo de recurso, no append, mantém o nó antigo de cada
  bloco igual (como o `parse_whole_append` do kit) e conta os iguais do começo em `preserved_blocks`.
  `ParsedUpdate::new` do kit ganhou `pure_append` e `preserved_blocks`; `splice_appended_blocks` segue o do kit
  (conta que cresce ou encolhe), limitado aos blocos preservados e também com contagem igual (cauda reescrita).
- `src/text/format/markdown.rs`: o frontmatter desligado na cauda passou para o `to_mdast` protegido do kit, que cai
  em texto puro quando o parser entra em pânico. O item da lista de notas de rodapé, novo no kit, nasce com `value: None`.
- `src/text/block_column.rs`: sem o `impl IntoElement` próprio, porque o `gpui` oficial tem a implementação genérica
  para todo `Element`.
- `src/text/node.rs`: a fonte do código na linha segue o `typography.mono` do kit (o `Theme` agora vem por valor).
- `src/text_selection.rs`: descartado o ajuste que encerrava a seleção num movimento sem o botão esquerdo. O kit 1.0 faz
  o mesmo na fase de captura (`event.pressed_button != Some(MouseButton::Left)` → `state.end`); o arquivo voltou ao
  original.
- `src/text/inline.rs`: o clique em link depois de uma seleção segue igual; o kit ainda registrava o `MouseUp` do link
  só sem seleção no desenho anterior.
