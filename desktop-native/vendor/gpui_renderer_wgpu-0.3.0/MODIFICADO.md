# Cópia do gpui_renderer_wgpu 0.3.0

Origem: crate `gpui_renderer_wgpu` 0.3.0 do crates.io (zed-industries/gpui, sucessor do `gpui-pre-wgpu`), checksum
`4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60`, licença Apache-2.0 (`LICENSE-APACHE`).
Entra no build por `[patch.crates-io]` em `desktop-native/Cargo.toml`. Arquivos alterados: `src/wgpu_renderer.rs`,
`src/shaders.wgsl`, `src/gpui_renderer_wgpu.rs`, `src/wgpu_context.rs` e o novo `src/blur_kernel.rs`.

O desfoque de fundo foi portado do zui `18a89af`: kernel, WGSL e renderer wgpu. O renderer intercala as passadas pela ordem da cena, usa `COPY_SRC` na superfície quando disponível ou um alvo copiável intermediário, reutiliza o scratch e o libera após 30 quadros sem desfoque.

O redesenho parcial foi portado do PR #62455 de zed-industries/zed (`d9c29a3`, Apache-2.0): `draw_with_damage` desenha
numa textura que persiste entre quadros, redesenha só as regiões que mudaram (cada draw sob o scissor da região) e copia
a textura para a imagem da swapchain, que precisa aceitar `COPY_DST`; sem isso, volta ao desenho inteiro. Diferente do
Zed, a região que toca o que um desfoque lê cresce até a área inteira dele (incluindo o alcance das amostras das
passadas reduzidas), porque os pixels guardados ali já estão compostos, e desfoque fora das regiões não é refeito.
`GPUI_EXPERIMENTAL_PARTIAL_RENDER=0` (lido no `gpui-pre`) desliga.

Na 0.3.7 o renderer foi dividido em `WgpuRenderer` (superfície) e `WgpuRendererCore` (dispositivo, usado também pelo
renderer headless de teste). O desfoque, o scratch e a textura persistente moram no core e somem com ele; as dimensões
vêm da textura do quadro, não da configuração da superfície. O dano pendente e as flags `COPY_SRC`/`COPY_DST` da
superfície ficam no `WgpuRenderer`.

Navegador embutido (Linux): o WPE WebKit entrega quadros em DMA-BUF, importados sem cópia como `wgpu::Texture` no
dispositivo do próprio GPUI. Para isso `wgpu_context.rs` cria o dispositivo Vulkan com
`VK_EXT_image_drm_format_modifier` quando o adaptador suporta (`as_hal` + `open_with_callback` +
`create_device_from_hal`; senão, `request_device` como antes) e guarda uma cópia do par em
`WgpuContext::shared_device()`, trocada a cada contexto novo (recuperação de GPU inclusive); quando cai no
`request_device` por adaptador sem Vulkan ou sem a extensão, o motivo sai no log. O renderer desenha
`PrimitiveBatch::Surfaces` como sprite policromático no pipeline `poly_sprites` (`draw_surfaces`), com a textura da
superfície no lugar do atlas. Opacidade negativa marca a textura como opaca e o `fs_poly_sprite` força alpha 1, porque
em XRGB/XR24 o byte X não é alpha. Fora do Linux, `Surfaces` continua sem desenho.

Textura `Rgba8Unorm` é a exceção: vem de quadro decodificado (o screencast do Chromium) com alpha de verdade, não
pré-multiplicado, e vai com opacidade 1; o `blend_color` multiplica o rgb pelo alpha quando o alvo é pré-multiplicado.
A página da conversa usa isso para o fundo transparente; o JPEG do painel tem alpha 255 e sai igual. O DMA-BUF do WPE
entrava como `Bgra8Unorm` e seguiria opaco.

## Atualização gpui-pre-wgpu 0.3.12 → gpui_renderer_wgpu 0.3.0

O upstream passou a pintar os quads opacos num pré-passe com profundidade (`Depth32Float`, teste `Greater`, textura
transitória) antes dos lotes, trocou a rasterização de caminhos por intermediária por ladrilhos (`path_tiles`) desenhados
no próprio passe, levou o `premultiplied_alpha` para as pipelines e foi para o wgpu 31. Onde isso tocou os ajustes:

| Ajuste | Estado | Por quê |
|---|---|---|
| Desfoque: quebra do passe principal em cada desfoque | adaptado | o passe retomado leva a profundidade (limpa, `Discard`), as consultas de GPU do benchmark (`FrameQueries`) e o grupo 0, que o upstream agora liga uma vez por passe |
| Desfoque × pré-passe de opacos | novo | o pré-passe para no primeiro desfoque processado (`opaque_prepass_end`); os opacos seguintes vão no próprio lote de quads, na ordem. Sem isso a cópia borrada já teria opacos que ficam por cima do vidro. Limpar a profundidade na retomada basta, porque tudo o que vem depois está por cima |
| Pipelines do desfoque e `clear_region` | adaptado | a composição e o `clear_region` declaram a profundidade do passe sem testar nem gravar (`Always`); as passadas do desfoque, em passes próprios, ficam sem profundidade. Montadas fora do `create_pipeline` do upstream, que agora sempre põe profundidade |
| `vs_backdrop_blur` | adaptado | o upstream removeu `distance_from_clip_rect`; usa `distance_from_clip_rect_impl` com a posição já calculada |
| `target_format` | adaptado | o upstream o deixou só em teste/benchmark; voltou a existir sempre, porque dá o formato das texturas do desfoque e do quadro persistente |
| `invalidate_intermediate_textures` soltando scratch e quadro copiável do desfoque | descartado | a função sumiu com a intermediária dos caminhos; as duas texturas já se refazem quando o tamanho muda e somem após 30 quadros sem desfoque. A textura persistente continua invalidada nos mesmos pontos (falha, superfície nova, alpha, subpixel) e destruída no resize |
| Pular lote de caminhos fora das regiões do redesenho parcial | descartado | existia para não pagar a intermediária de tela cheia; os ladrilhos agora são um draw comum, recortado por região como os demais |
| Superfícies como sprite policromático (`fs_poly_sprite`) | adaptado | o upstream ganhou um atalho para sprite simples que sai antes do teste de opacidade; a opacidade negativa é tratada antes dele |
| Liberação de texturas do atlas após o `present` (upstream) | mantido nos dois caminhos | o desenho direto e o parcial apresentam em pontos diferentes; os dois chamam `take_dropped_textures` |
| Dispositivo Vulkan com `VK_EXT_image_drm_format_modifier` | mantido | só ganhou `default_queue` no `DeviceDescriptor` do wgpu 31; `as_hal`, `open_with_callback` e `create_device_from_hal` não mudaram |
