---
name: hangar-video
description: Produza ou revise vídeos de divulgação do Hangar, incluindo apresentação geral, demonstração de recurso, série e novidades de versão. Use para planejar roteiro, gravar o app, animar, narrar, legendar e exportar. Não se aplica ao player, a anexos de vídeo nem a relatórios de bugs.
---

# Vídeos do Hangar

Trabalhe no checkout do Hangar. Use os caminhos a partir da raiz. Respeite o pedido atual, inclusive se for só um roteiro, uma prévia de cores ou a correção de uma fala. Preserve as versões aprovadas.

1. **Escolha a história.** Para uma apresentação geral, mostre primeiro o desktop. Para um recurso, escolha um problema e termine mostrando o resultado. Para uma versão, confirme o que entrou na versão pelas notas e pelo código. Confira [direção e aprendizados](references/direction.md).
2. **Selecione as cenas.** Abra o [catálogo](../../../site/tools/video/catalog.json). Confira na gravação a interação e a versão da interface. Se não houver uma tomada adequada, [grave uma nova](references/capture.md). Um desenho pode explicar o fluxo. Identifique o que foi ilustrado ao entregar.
3. **Monte uma prévia.** Comece pelo [exemplo de desktop](../../../site/tools/video/examples/desktop.json). A [receita de produção](references/production.md) inclui os comandos, o formato do roteiro, Remotion, clipes do HyperFrames, áudio e solução de falhas. Mostre uma proposta visual nova antes de exportar a série toda. Se a pessoa pediu para escolher antes, aguarde a escolha.
4. **Finalize.** Só gere narração paga quando solicitada ou autorizada. Escolha a voz pela [tabela de vozes](references/production.md#voz-e-trilha): ElevenLabs (`--voice`) ou OmniVoice com a Thalia (`--omnivoice thalia`), no estilo `calmo` para tutorial e `animado` para apresentação. Com a Thalia, credite a voz na publicação. Use a grafia oficial na imagem e a pronúncia aprovada no áudio. Confira o arquivo final nos formatos pedidos, incluindo cortes, dados pessoais, ritmo das legendas, sons e fim das falas. Apresente os caminhos dos MP4 e indique as limitações reais da conferência. Publicação é uma ação separada.

## Primeiro uso

Com Node da versão em `.node-version`, npm, FFmpeg com libx264 e ffprobe no PATH:

```sh
npm --prefix site/tools/video ci
npm --prefix site/tools/video run preview
```

O resultado são dois vídeos de 13 segundos em `site/tools/video/out/preview-*/`. A primeira execução pode baixar o navegador do Remotion. A prévia padrão usa só os recursos do checkout, sem voz, música ou chave.

Se o cliente não reconhecer o atalho do Claude, inclusive no Windows sem suporte a links simbólicos, abra `.agents/skills/hangar-video/SKILL.md` diretamente.
