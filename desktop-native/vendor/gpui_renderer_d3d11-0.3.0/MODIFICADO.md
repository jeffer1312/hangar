# Cópia do gpui_renderer_d3d11 0.3.0

Origem: crate `gpui_renderer_d3d11` 0.3.0 do crates.io, checksum `45d177a9bb51b2ce8ec40209b89bee463d9571e4cb6844546ee8455512e07447`, licença Apache-2.0.
É o renderer DirectX que até a 0.3.12 morava no `gpui-pre-windows` (`directx_*.rs`, `shaders.hlsl`, `build.rs`); a janela e os
eventos foram para o `gpui_platform_windows`, com o `MODIFICADO.md` dele.

Desfoque de fundo portado de `zeronsh/zui` na revisão `18a89af`. Arquivos alterados:

- `build.rs`: `backdrop_pass` e `backdrop_composite` em `SHADER_MODULES`. O upstream passou a pré-compilar todo shader com o
  `fxc.exe` (também no debug, que antes compilava em tempo de execução), então a lista vale para os dois perfis.
- `src/directx_renderer.rs`: intercala o desfoque pela ordem da cena, registra seus shaders (`ShaderModule::BackdropPass`/
  `BackdropComposite` em `shader_bytes`) e libera recursos ociosos ou após resize.
- `src/shaders.hlsl`: adiciona as passadas de desfoque e composição.
- `src/directx_renderer/backdrop.rs`: prepara texturas, shaders e buffers DirectX sob demanda, desenha e recompõe a região
  desfocada. Ao terminar, devolve o alvo principal junto com o buffer de profundidade novo do upstream.

O desfoque usa o registrador b2 porque b0 e b1 pertencem a `GlobalParams` e `BatchParams`; ao restaurar o estado, preserva b1.
`NOTICE` preserva o aviso de atribuição do zui.

Passe opaco adiantado e desfoque: a 0.3.0 desenha antes de tudo, com profundidade, os retângulos opacos da cena
(`OpaqueQuadPipeline`), e o passe comum de quads os descarta. O desfoque copia o alvo na ordem da cena, então a cópia já
teria os opacos que vêm depois dele e o conteúdo opaco do painel de vidro sairia desfocado por baixo. O passe adiantado
para no primeiro desfoque: `render_scene` calcula `opaque_prepass_end` (quantos quads vêm antes do primeiro desfoque),
`draw_opaque_quads` cobre só esses, e o campo novo `opaque_prepass_end` de `GlobalParams` (no lugar de metade do
`global_pad`) faz o `quad_vertex` pintar no passe comum os opacos daí em diante. Sem desfoque na cena, é o upstream.

Navegador embutido: o alvo do DirectComposition com `CreateTargetForHwnd(hwnd, false)` é do upstream desde a 0.3.12.

Redesenho parcial (`src/directx_renderer.rs`, `src/directx_renderer/backdrop.rs`; a janela chama `draw_with_damage`, agora
`pub` porque atravessa o crate):

- O quadro é desenhado numa textura persistente (`render_target` passou a ser ela) e copiado para o back buffer, que
  fica num campo próprio. Sem dano visível desde o último present, nada é copiado nem apresentado.
- `draw_with_damage` acumula o dano pendente; o plano junta tudo num só retângulo de tesoura, crescido até cobrir a
  área que cada desfoque de fundo amostra (`blur_footprint`, mesma folga do wgpu). Acima de 70% da janela, ou com a
  textura inválida (criação, resize, device lost, erro), o quadro é inteiro.
- Só a região é limpa (`ClearView` pelo `device_context1` do upstream, quando o dispositivo declara suporte: campo
  `clear_view`; sem ele, todo quadro é inteiro). A profundidade continua limpa inteira, porque fora da tesoura nada a lê.
  Desfoque fora da região é pulado. A tesoura vale só dentro do `render`, porque o rasterizador de emoji colorido usa o
  mesmo contexto.
- `Present1` leva a região como retângulo sujo, o que deixa o DWM e o RDP mandarem só ela.
- `GPUI_DX_PARTIAL_RENDER=0` força o quadro inteiro, para comparar.
- Descartado na 0.3.0: limpar só a região da textura MSAA dos caminhos. O upstream trocou a rasterização MSAA intermediária
  por ladrilhos (`PathTile`) desenhados direto no alvo, que a tesoura já limita.

Superfície externa (página da conversa): `SurfaceTexture` (`src/directx_devices.rs`, exportada na raiz
`src/gpui_renderer_d3d11.rs`; até a 0.3.12 era `gpui_windows::SurfaceTexture`) é uma textura RGBA no device em que o GPUI
desenha, criada de qualquer thread (`new`) e escrita na thread da janela (`write`, pelo contexto imediato).
`DirectXDevices::new` guarda o device atual para isso, trocado na perda do device; `is_current` avisa o dono para criar
outra. `draw_surfaces` (`src/directx_renderer.rs`) desenha cada `PaintSurface` como um sprite policromático cuja peça é a
textura inteira, num pipeline próprio (`surface_sprites`), e pula a textura de um device perdido. Com o passe opaco
adiantado, a profundidade da superfície é a do lote, como a dos sprites do upstream.

Compilada e conferida em Windows até a 0.3.12 (VM sem GPU, D3D11 no WARP, via RDP). A versão 0.3.0 ainda não foi compilada.
