# Cópia do gpui_platform_windows 0.3.0

Origem: crate `gpui_platform_windows` 0.3.0 do crates.io, checksum `95287a8a84146797f782a341fabb59650cb433cb24c5b02711406c3a5b30b700`, licença Apache-2.0.
É a janela, os eventos e a plataforma que até a 0.3.12 moravam no `gpui-pre-windows`; o renderer DirectX foi para o
`gpui_renderer_d3d11`, com o `MODIFICADO.md` dele (desfoque, redesenho parcial, `SurfaceTexture`).

Redesenho parcial: `PlatformWindow::draw_with_damage` (`src/window.rs`) repassa o dano ao renderer, que agora é o
`GraphicsRenderer` de `src/graphics.rs` (o `D3D11Renderer` com a feature `d3d11`). O substituto sem `d3d11` ganhou o
mesmo método.

Bandeja: `PlatformWindow::set_hidden` em `src/window.rs`, com `ShowWindowAsync` (`SW_HIDE`/`SW_SHOW`). A janela passou a
guardar o estado em `self.inner`.

Tecla física: `physical_digit(lparam)` (`src/events.rs`) mapeia os códigos de varredura 0x02 a 0x0B (sem o bit de
tecla estendida) para `KeyDownEvent::physical_digit`.

IMM: `retrieve_composition_cursor_position` e `should_use_ime_cursor_position` (`src/events.rs`) não convertem o
tamanho negativo de erro de `ImmGetCompositionStringW` em `usize`; virava um `vec!` impossível e o app abortava.
