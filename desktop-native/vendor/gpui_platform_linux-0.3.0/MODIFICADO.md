# Cópia modificada do gpui_platform_linux 0.3.0

Origem: crate `gpui_platform_linux` 0.3.0 do crates.io (antes `gpui-pre-linux`), checksum `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`, licença Apache-2.0 (`LICENSE-APACHE`).
Entra no build por `[patch.crates-io]` em `desktop-native/Cargo.toml`.

`src/linux/wayland/window.rs` e `src/linux/x11/window.rs` implementam `PlatformWindow::draw_with_damage`, que repassa
ao renderer wgpu (`gpui_renderer_wgpu`) a região da cena que mudou desde o último quadro. Portado do PR #62455 de zed-industries/zed
(revisão `d9c29a3`), Apache-2.0. Cada arquivo alterado traz um aviso no cabeçalho.

Bandeja: `PlatformWindow::set_hidden` nos dois backends. No Wayland (`src/linux/wayland/window.rs`) esconder destrói
o toplevel e o `xdg_surface`, tira o buffer da `wl_surface` e cria os dois de novo nela, sem commit; mostrar reaplica
título, `app_id`, tamanhos e modo de decoração e faz o commit inicial, que traz o configure como na criação da janela.
A superfície e o renderer são os mesmos do começo ao fim, e o laço de quadros fica em `Unconfigured` enquanto a janela
está escondida. Vale só para a janela principal (sem pai e sem diálogo), e não toca nos callbacks, porque o app chama
de dentro do aviso de fechar. Só desmapear com buffer nulo não serve: o Hyprland não manda configure no commit
seguinte. No X11
(`src/linux/x11/window.rs`) é `UnmapWindow`/`MapWindow`.

Colar arquivo: com `text/uri-list` na oferta, o `read()` do CLIPBOARD no Wayland (`src/linux/wayland/clipboard.rs`)
e o `get_any` do X11 (`src/linux/x11/clipboard.rs`) devolvem `ExternalPaths` mais o texto que o dono ofereceu, como o
macOS e o Windows já fazem; sem texto do dono, os caminhos um por linha. A seleção primária continua só texto e o
arrastar não muda. Leitura das linhas e montagem do item em `parse_uri_list` e `file_list_item`
(`src/linux/platform.rs`). No X11 o `Inner::read` foi dividido em `targets` + `read_from` para o colar consultar o
TARGETS uma vez só e escolher dele o uri-list e o texto.

Composição de acento: `compose_key` (`src/linux/platform.rs`) não alimenta a composição quando Ctrl, Alt ou Super estão
apertados e a zera, para um atalho não iniciar nem levar uma tecla morta para a letra seguinte. Usada no Wayland e no
X11; quando a composição volta a `Nothing` com pré-edição pendente, a pré-edição é desmarcada.

Colar imagem grande no X11: `src/linux/x11/clipboard.rs` entrega por INCR o dado maior que o pedido máximo do servidor
(`IncrTransfer`, `next_server_event` com `poll` em fatias) e mantém o repasse ao gerenciador de área de transferência vivo
enquanto os blocos avançam (geração por cópia, prazo por inatividade). Na 0.3.0 o upstream trocou o `HashMap` do cache de
átomos por `FxHashMap`; as transferências seguem no `HashMap` da std.

Tecla física: `physical_digit(keycode)` (`src/linux/platform.rs`) mapeia os códigos xkb 10 a 19 da fileira de números
para `KeyDownEvent::physical_digit`, no Wayland (tecla e repetição) e no X11. O commit do IME passa `None`.

Copiar imagem: `write_to_clipboard` oferece e envia `ClipboardEntry::Image` pelo MIME real no Wayland
(`src/linux/wayland/client.rs` e `clipboard.rs`, com `O_NONBLOCK` no pipe para não travar em imagens grandes) e pelo
`set_image` no X11 (`src/linux/x11/client.rs` e `clipboard.rs`, usando o átomo do formato da imagem em vez de fixar
PNG), alinhando o Linux ao que Windows e macOS já fazem.

Modificadores presos ao perder foco no Wayland: `wl_keyboard::Event::Leave` (`src/linux/wayland/client.rs`) zera
os modificadores `depressed`/`latched` no `xkb::State` e limpa `state.modifiers` (preservando `locked`/CapsLock),
evitando que atalhos globais do compositor (ex.: captura de tela `Super+Shift+S` que rouba foco sem entregar o
`KeyUp`) deixem `Super`/`Shift` travados e bloqueiem a digitação no chat ao voltar para a janela. `Event::Enter`
também ressincroniza `state.modifiers` e `state.capslock` a partir do estado xkb atual.
