# Cópia do gpui_platform_macos 0.3.0

Origem: crate `gpui_platform_macos` 0.3.0 do crates.io, checksum `c824aeadb7d718d6407c7cb61912844a89e948085419446b641af737657d3afd`, licença Apache-2.0.
Substitui a cópia do `gpui-pre-macos` 0.3.12.

Esta cópia entra no build por `[patch.crates-io]` e usa a cópia modificada de `gpui_platform_apple`.

Tecla física: `physical_digit(key_code)` (`src/events.rs`) mapeia os códigos virtuais `kVK_ANSI_1` a `kVK_ANSI_0` para
`KeyDownEvent::physical_digit`; o `KeyDownEvent` do `do_command_by_selector` (`src/window.rs`) passa `None`. Na 0.3.0 o
`parse_keystroke` vizinho passou a `pub(super)`; o ajuste não mudou. Não compilado aqui; o CI do `native.yml` compila no macOS.
