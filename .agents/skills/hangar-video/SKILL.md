---
name: hangar-video
description: Produza ou revise vídeos do Hangar, de apresentações e novidades a tutoriais de instalação e uso. Use para planejar roteiro, gravar o app, animar, narrar, legendar e exportar. Não se aplica ao player, a anexos de vídeo nem a relatórios de bugs.
---

# Vídeos do Hangar

Trabalhe no checkout do Hangar. Use os caminhos a partir da raiz. Respeite o pedido atual, inclusive se for só um roteiro, uma prévia de cores ou a correção de uma fala. Preserve as versões aprovadas.

1. **Escolha a direção pelo objetivo de quem assiste.** A escolha explícita da pessoa prevalece.
   - **Apresentação e divulgação** — para conhecer o produto, descobrir um recurso ou ver novidades, siga a [direção da série](references/direction.md) e mantenha a composição do exemplo de desktop.
   - **Tutorial** — para repetir uma tarefa, como instalar o Hangar ou conectar o celular, siga a [direção de tutorial](references/tutorial.md) e veja a amostra de movimento. Use o exemplo do passo 3 apenas como referência para os dados dos clipes.
2. **Selecione as cenas.** Abra o [catálogo](../../../site/tools/video/catalog.json). Confira na gravação a interação e a versão da interface. Se não houver uma tomada adequada, [grave uma nova](references/capture.md). Um desenho pode explicar o fluxo. Identifique o que foi ilustrado ao entregar.
3. **Monte uma prévia.** Comece pelo [exemplo de desktop](../../../site/tools/video/examples/desktop.json). A [receita de produção](references/production.md) inclui os comandos, o formato do roteiro, Remotion, clipes do HyperFrames, áudio e solução de falhas. Mostre uma proposta visual nova antes de exportar a série toda. Se a pessoa pediu para escolher antes, aguarde a escolha.
4. **Finalize.** Só gere narração paga quando solicitada ou autorizada. Escolha a voz pela [tabela de vozes](references/production.md#voz-e-trilha): ElevenLabs (`--voice`) ou OmniVoice com a Thalia (`--omnivoice thalia`), no estilo `calmo` para tutorial e `animado` para apresentação. Com a Thalia, credite a voz na publicação. Use a grafia oficial na imagem e a pronúncia aprovada no áudio. Confira o arquivo final nos formatos pedidos, incluindo cortes, dados pessoais, ritmo das legendas, sons e fim das falas. Apresente os caminhos dos MP4 e indique as limitações reais da conferência. Publicação é uma ação separada.

## Primeiro uso do modelo de divulgação

Com Node da versão em `.node-version`, npm, FFmpeg com libx264 e ffprobe no PATH:

```sh
npm --prefix site/tools/video ci
npm --prefix site/tools/video run preview
```

O resultado são dois vídeos de 13 segundos em `site/tools/video/out/preview-*/`. A primeira execução pode baixar o navegador do Remotion. A prévia padrão usa só os recursos do checkout, sem voz, música ou chave.

Se o cliente não reconhecer o atalho do Claude, inclusive no Windows sem suporte a links simbólicos, abra `.agents/skills/hangar-video/SKILL.md` diretamente.
