# Cópia do gpui_platform_apple 0.3.0

Origem: crate `gpui_platform_apple` 0.3.0 do crates.io, checksum `40c66e5c761edd470af0006b280667165bc660767e4baf1f426eed6315ee7c52`, licença Apache-2.0.
Substitui a cópia do `gpui-pre-apple` 0.3.12.

Desfoque de fundo portado de `zeronsh/zui` na revisão `18a89af`. Só portado por leitura: o `.metal` e o desfoque nunca
rodaram num Mac, e esta versão ainda não passou nem pela checagem de tipos. Arquivos de origem alterados:

- `src/metal_renderer.rs`: intercala o desfoque na ordem da cena, copia a região, aplica `MPSImageGaussianBlur` e recompõe no Metal.
  Adaptado à 0.3.0, que desenha com profundidade: os retângulos opacos vão num pré-passe antes de tudo. O pré-passe
  agora para no primeiro desfoque (`opaque_prepass_end`) e os opacos seguintes são desenhados no lote deles, senão a cópia
  do desfoque já teria o que fica por cima dele. Cada desfoque fecha o passe e abre outro que carrega a cor
  (`new_command_encoder_for_texture` voltou a aceitar cor de limpeza opcional), limpa a profundidade e repõe os valores
  globais. O desfoque é enviado com as outras instâncias (`InstanceBindings::backdrop_blurs`) e desenhado como faixa de
  4 vértices; o `build_pipeline_state_no_blend` saiu, porque o upstream passou a aceitar `blending: false`.
- `src/shaders.metal`: desenha a região desfocada com recorte e cantos arredondados; o vértice segue o padrão novo
  (`clip_to_mask` no lugar de `clip_distance`, tamanho da tela em `GlobalInputIndex_ViewportSize`).
- `build.rs`: exporta os tipos para o cabeçalho do shader e procura o gpui primeiro em `../gpui-<versão>` (a cópia
  vendorizada, que tem o `BackdropBlur`): o `cargo metadata` do upstream roda fora do projeto e acharia o do crates.io.
  A cópia `vendor/gpui/src/scene.rs` da versão antiga saiu: o upstream não lê mais o gpui de dentro do crate.

`NOTICE` preserva o aviso de atribuição do zui.
