# Cópia modificada do gpui-pre 0.3.12

Origem: crate `gpui-pre` 0.3.12 do crates.io, checksum `29db89613527079737f53752eab27fb65c9a7dd94979256c65a0e590c9fd34d8`, licença Apache-2.0 (`LICENSE-APACHE`).

`KeyBinding::load_with_mapper` (`src/keymap/binding.rs`): `load` para quem tem o mapper de teclado e não o `App`.
Entra no build por `[patch.crates-io]` em `desktop-native/Cargo.toml`.

`src/scene.rs` e `src/window.rs` foram modificados pelo Hangar para receber regiões de desfoque do conteúdo já pintado. O mecanismo de ordem, repetição de cenas guardadas e a entrada de pintura foram portados de `zeronsh/zui` na revisão `18a89af`, também Apache-2.0. Cada arquivo alterado traz um aviso no cabeçalho.

O renderer usa essas regiões em uma etapa posterior. Sem suporte no renderer, `paint_backdrop_blur` não muda os pixels; quem chama deve manter um preenchimento translúcido como reserva.

`src/scene_damage.rs` (novo), `src/window.rs`, `src/platform.rs` e `src/scene.rs` foram portados do PR #62455 de
zed-industries/zed (`d9c29a3`, Apache-2.0): a janela compara a cena nova com a anterior, pula a apresentação quando
nada mudou e entrega a região mudada ao renderer (`PlatformWindow::draw_with_damage`). Os desfoques entram na
comparação. Ligado por padrão; `GPUI_EXPERIMENTAL_PRESENT_SKIP=0`, `GPUI_EXPERIMENTAL_PARTIAL_RENDER=0` e
`GPUI_EXPERIMENTAL_ORDER_TOLERANT_DAMAGE=0` desligam cada parte. `src/path_builder.rs` reexporta `LineCap`.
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
as implementações ficam nas cópias de gpui-pre-linux e gpui-pre-windows.

Tecla física da fileira de números: `KeyDownEvent::physical_digit` (`src/interactive.rs`) leva o dígito pela posição
da tecla, seja qual for o layout, preenchido pelas cópias de gpui-pre-linux, gpui-pre-windows e gpui-pre-macos. Com
Shift a tecla chega como símbolo, e o Hangar escolhe a sessão por Ctrl+Shift+número em qualquer layout. Os
construtores de `KeyDownEvent` daqui (`window.rs`, `elements/div.rs`) passam `None`.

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
teste em `scene_damage.rs`): lá a textura é a `SurfaceTexture` do gpui-pre-windows.

Texto maior em todo o app: `set_text_offset(px)` (`src/window.rs`) guarda um deslocamento global, e `Window::text_style`
soma esse valor ao tamanho da fonte e à entrelinha fixa de todo texto da janela. Ajuste "Texto da interface" da Aparência
(`ui_text_offset`), que um tema pode ligar.

- `src/window.rs`: `without_text_offset` tira o deslocamento de um tamanho lido de `text_style()` antes de ele voltar a um estilo, para quem mede e depois repassa o tamanho (o fluxo de texto do `gpui-base`).

Lugar da leitura proibida: `EntityMap::read`, `Entity::read`, `Entity::read_with`, `WeakEntity::read_with` e
`AppContext::read_entity` (`src/app/entity_map.rs`, `src/gpui.rs`) levam `#[track_caller]`. O pânico "cannot read X
while it is already being updated" passa a apontar a linha do app que leu, e não `entity_map.rs`; no binário publicado,
sem símbolos, era a única pista.
