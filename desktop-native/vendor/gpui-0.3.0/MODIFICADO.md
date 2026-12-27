# Cópia modificada do gpui 0.3.0

Origem: crate `gpui` 0.3.0 do crates.io (o oficial de zed-industries/gpui, que substituiu o `gpui-pre` 0.3.12), checksum `92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c`, licença Apache-2.0 (`LICENSE-APACHE`).

`KeyBinding::load_with_mapper` (`src/keymap/binding.rs`): `load` para quem tem o mapper de teclado e não o `App`.
Entra no build por `[patch.crates-io]` em `desktop-native/Cargo.toml`.

`src/scene.rs` e `src/window.rs` foram modificados pelo Hangar para receber regiões de desfoque do conteúdo já pintado. O mecanismo de ordem, repetição de cenas guardadas e a entrada de pintura foram portados de `zeronsh/zui` na revisão `18a89af`, também Apache-2.0. Cada arquivo alterado traz um aviso no cabeçalho.

O renderer usa essas regiões em uma etapa posterior. Sem suporte no renderer, `paint_backdrop_blur` não muda os pixels; quem chama deve manter um preenchimento translúcido como reserva.

`src/scene_damage.rs` (novo), `src/window.rs`, `src/platform.rs` e `src/scene.rs` foram portados do PR #62455 de
zed-industries/zed (`d9c29a3`, Apache-2.0): a janela compara a cena nova com a anterior, pula a apresentação quando
nada mudou e entrega a região mudada ao renderer (`PlatformWindow::draw_with_damage`). Os desfoques entram na
comparação. O dano do sprite girado sai de `TransformationMatrix::transform_bounds`: a conta do PR transpunha a matriz de
novo, e o `Spinner` que saía ou entrava num ângulo qualquer nem se apagava nem aparecia (teste em `desktop-native/src/motion.rs`). Ligado por padrão; `GPUI_EXPERIMENTAL_PRESENT_SKIP=0`, `GPUI_EXPERIMENTAL_PARTIAL_RENDER=0` e
`GPUI_EXPERIMENTAL_ORDER_TOLERANT_DAMAGE=0` desligam cada parte.
`Window::text_input_focused` expõe se o foco está num campo de texto, para teclas como Home/End decidirem se são dele.

`src/window.rs` e `src/element.rs` também guardam, só enquanto houver um receptor instalado por `Window::set_element_map_sink`, os elementos com id do quadro (`ElementRecord`: caminho de ids, bounds lógicos, visível). Views em cache copiam a faixa junto com os hitboxes. Sem receptor nada é registrado. O app usa isso no mapa de elementos das provas (`HANGAR_NATIVE_UI_MAP`).

Na passagem para 0.3.7 as funções `present_skip_enabled`/`partial_render_enabled` foram postas antes da doc e do
`#[inline(always)]` de `with_element_arena`; antes elas ficavam no meio e roubavam o atributo e a doc dessa função.

Navegador embutido (Linux): `PaintSurface` ganhou `texture` (`Arc<dyn Any + Send + Sync>`, um `wgpu::Texture` no
renderer wgpu) e `Window::paint_surface(bounds, texture)` pinta essa textura externa na fase de pintura, sob a máscara
de conteúdo atual. O macOS mantém o `image_buffer` de antes. Os pixels da superfície mudam com a primitiva idêntica,
e a comparação de cenas já trata toda superfície como dano nos dois quadros (`accumulate_surface_damage` em
`scene_damage.rs`), então um quadro com superfície nunca é pulado; o teste `identical_surface_frames_are_still_damaged`
trava isso.

Bandeja: `PlatformWindow::set_hidden` (padrão sem efeito) e `Window::set_hidden(hidden)` escondem a janela sem
destruí-la e a mostram de novo, para a opção "Manter na bandeja ao fechar". O upstream não tem como esconder uma janela;
as implementações ficam nas cópias de gpui_platform_linux e gpui_platform_windows.

Tecla física da fileira de números: `KeyDownEvent::physical_digit` (`src/interactive.rs`) leva o dígito pela posição
da tecla, seja qual for o layout, preenchido pelas cópias de gpui_platform_linux, gpui_platform_windows e gpui_platform_macos. Com
Shift a tecla chega como símbolo, e o Hangar escolhe a sessão por Ctrl+Shift+número em qualquer layout. Os
construtores de `KeyDownEvent` daqui (`window.rs`, `elements/div.rs`, e os testes de `key_dispatch.rs` e
`window/native_view.rs`) passam `None`.

Acessibilidade estável: a view em cache (`view.rs`, `prepaint_view`) que reaproveita o quadro anterior pulava o prepaint e
o paint dos filhos, e os nós de acessibilidade dela sumiam da árvore até a view repintar; leitores de tela e agentes
viam a árvore oscilar. Agora a view guarda os nós que emitiu (`A11yCapture`, `window/a11y.rs`) e os reemite no
reaproveitamento, com limites, foco e ações do quadro anterior (`prev_*` no `A11y`). Sem `author_id` explícito, o nó
recebe o caminho dos ids nomeados do elemento separados por `›` (`author_path`, `element.rs`), que vira `AccessibleId` no
AT-SPI e `AutomationId` no UIA.

Texto e leitura: texto visível vira folha `Label` (`Window::a11y_text`), controle sem rótulo é nomeado pelo texto de
dentro e área clicável sem papel vira botão (`window/a11y.rs`, `elements/div.rs`). Desenho adiado volta ao nó que o
adiou e é reemitido no reaproveitamento (`DeferredDraw`, `window.rs`). `Window::a11y_snapshot` devolve o último quadro em
texto (`window/a11y/snapshot.rs`, testado pela suíte do app) e `Window::retain_a11y_tree` mantém a árvore sem leitor
ligado. O clique pela acessibilidade só acontece se o elemento do nó estiver sob o ponto.

`PaintSurface::texture` e `Window::paint_surface(bounds, texture)` valem também no Windows (`scene.rs`, `window.rs`,
teste em `scene_damage.rs`): lá a textura é a `SurfaceTexture` do gpui_renderer_d3d11.

Texto maior em todo o app: `set_text_offset(px)` (`src/window.rs`) guarda um deslocamento global, e `Window::text_style`
soma esse valor ao tamanho da fonte e à entrelinha fixa de todo texto da janela. Ajuste "Texto da interface" da Aparência
(`ui_text_offset`), que um tema pode ligar.

- `src/window.rs`: `without_text_offset` tira o deslocamento de um tamanho lido de `text_style()` antes de ele voltar a um estilo, para quem mede e depois repassa o tamanho (o fluxo de texto do `gpui-base`).

View em cache com faixa velha: painel em cache reusado inteiro leva adiante o estado das views de dentro sem mover as
faixas delas, e a que está num `deferred` é preparada fora do `refreshing` do painel; ela reusava faixas de um quadro que já
não existia e estourava em `reuse_layouts`. `ViewElementState::painted_in` (`src/view.rs`) guarda o `Window::draw_count`
(`src/window.rs`) em que a view pintou, e ela só é reusada se foi no quadro anterior. Teste: `app/panes.rs`.

Lugar da leitura proibida: `EntityMap::read`, `Entity::read`, `Entity::read_with`, `WeakEntity::read_with` e
`AppContext::read_entity` (`src/app/entity_map.rs`, `src/gpui.rs`) levam `#[track_caller]`. O pânico "cannot read X
while it is already being updated" passa a apontar a linha do app que leu, e não `entity_map.rs`; no binário publicado,
sem símbolos, era a única pista.

Fim da lista com espaço interno: `StateInner::max_scroll_offset` (`src/elements/list.rs`) soma o `padding` de cima e de
baixo, como o layout, a roda e a barra de rolagem já faziam. Sem ele, quem rola até `max_offset_for_scrollbar` parava
antes do fim, com a última linha dentro do espaço reservado.

Linha que cresce por cima: `ListState::scroll_to_grown_item` (`src/elements/list.rs`) conta a posição a partir do fim da
linha e a resolve no mesmo layout que a mede. Até lá a linha guarda a altura antiga, para a roda não sair dela.

## Passagem para o gpui 0.3.0 (gpui-pre 0.3.12 → gpui 0.3.0)

- Desfoque de fundo, adaptado: a cena passou a dar ordem às camadas só quando a mais externa fecha (`push_layer` sem
  limites, `Layer`, `insert_layer`). O desfoque dentro de uma camada entra nela como um primitivo
  (`PaintOperation::BackdropBlur`) e recebe a ordem da camada em `insert_layer`; a camada com desfoque usa
  `max_shared_kind = Shadow`, para não dividir a ordem com o que está embaixo (só uma sombra no topo ainda divide).
  Fora de camada, ou numa camada partida por view nativa, ele ganha ordem própria (`insert_backdrop_blur_alone`). O
  `BatchIterator` continua cortando os lotes na ordem de cada desfoque; `first_order` cobre `NativeViews`. A sombra
  transparente de `paint_backdrop_blur` usa os campos novos (`shape_bounds`, `shape_corner_radii`, `inset` como
  `PaddedBool32`).
- Redesenho parcial, adaptado: os caminhos viraram `PaintedPath` (tiles), comparados por `PaintedPath::same_content` e
  danificados pela área pintada (`painted_bounds`, que já inclui a margem do antisserrilhado). View nativa (nova no
  upstream) não entra no diff e conta sempre como dano. Sprite animado (`SpriteAnimation`, novo) se move a cada
  apresentação sem cena nova: `advance_scene_animations` soma ao dano pendente onde ele estava e onde fica, e cena com
  animação nunca pula a apresentação.
- `PathVertex` com `PartialEq`, descartado: o upstream tirou o tipo.
- `LineCap` em `src/path_builder.rs`, descartado: o upstream já reexporta `LineCap` (agora de `lyon_path`).
- Os demais ajustes entraram sem mudança de intenção; `window/a11y/debug.rs` devolveu a doc de `to_json`, que o
  `snapshot` tinha tomado.
