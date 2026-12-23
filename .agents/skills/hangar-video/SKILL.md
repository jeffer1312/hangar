---
name: hangar-video
description: Produza ou revise vídeos do Hangar, de apresentações e novidades a tutoriais de instalação e uso, e dicas de IA para o Instagram no estilo caderno, com o robozinho. Use para planejar roteiro, gravar o app, animar, narrar, legendar e exportar. Não se aplica ao player, a anexos de vídeo nem a relatórios de bugs.
---

# Vídeos do Hangar

Trabalhe no checkout do Hangar. Use os caminhos a partir da raiz. Respeite o pedido atual, inclusive se for só um roteiro, uma prévia de cores ou a correção de uma fala. Preserve as versões aprovadas.

1. **Escolha a direção pelo objetivo de quem assiste.** A escolha explícita da pessoa prevalece.
   - **Comercial, apresentação e divulgação** — quem assiste precisa entender o que ganha com o recurso. Siga a [direção da série](references/direction.md). Use o exemplo de desktop como ponto de partida e adapte a composição à história.
   - **Tutorial** — quem assiste precisa conseguir repetir a tarefa e reconhecer o resultado. Siga a [direção de tutorial](references/tutorial.md) e veja a amostra de movimento. Use o exemplo do passo 3 apenas como referência para os dados dos clipes.
   - **Dica de IA para o Instagram** — quem assiste precisa aprender uma coisa útil, mesmo sem usar o Hangar. Siga a [direção do caderno](references/caderno.md), que tem roteiro, modelo e comando próprios e substitui os passos 2 a 4. Mostre os quadros antes de exportar.
   - Se a mesma função tiver um comercial para o Instagram e um tutorial dentro do Hangar, aproveite a mesma situação em dois roteiros. No comercial, mostre o benefício. No tutorial, ensine como chegar a ele.
   - **Referência opcional** — quando ajudar a resolver uma cena, consulte a [Lowkey](https://lowkey.so/). Escolha uma técnica concreta de abertura, movimento ou transição e recrie o efeito com material próprio do Hangar. Preserve a identidade da série.
2. **Selecione as cenas.** Abra o [catálogo](../../../site/tools/video/catalog.json). Confira na gravação a interação e a versão da interface. Se não houver uma tomada adequada, [grave uma nova](references/capture.md). Um desenho pode explicar o fluxo. Identifique o que foi ilustrado ao entregar.
3. **Monte uma prévia.** Comece pelo [exemplo de desktop](../../../site/tools/video/examples/desktop.json). A [receita de produção](references/production.md) inclui os comandos, o formato do roteiro, Remotion, clipes do HyperFrames, áudio e solução de falhas. Mostre uma proposta visual nova antes de exportar a série toda. Se a pessoa pediu para escolher antes, aguarde a escolha.
4. **Narre com a Lia natural (VoxCPM2).** Essa é a voz padrão dos vídeos do Hangar neste perfil, tanto em tutoriais quanto em apresentações. Use o [perfil pessoal e o comando de produção](references/production.md#voz-e-trilha) com `--lia` para garantir que a voz esteja disponível. Preserve o timbre, a altura, os formantes, a cadência e a velocidade. Ajuste somente o volume e as pausas. Não mude de voz por conta própria. Thalia (OmniVoice) e ElevenLabs são alternativas explícitas. Só use síntese paga com autorização.
5. **Finalize.** Confira a pronúncia e as falas completas, o ritmo das legendas, a trilha, os cortes e os dados sensíveis nos dois formatos. Apresente os caminhos dos MP4 e diga o que conseguiu conferir. Publicação é uma ação separada.

## Primeiro uso do modelo de divulgação

Com Node da versão em `.node-version`, npm, FFmpeg com libx264 e ffprobe no PATH:

```sh
npm --prefix site/tools/video ci
npm --prefix site/tools/video run preview
```

O resultado são dois vídeos de 13 segundos em `site/tools/video/out/preview-*/`. A primeira execução pode baixar o navegador do Remotion. A prévia padrão usa só os recursos do checkout, sem voz, música ou chave. Para exportar sem gerar narração nem usar o Colab, rode `npm --prefix site/tools/video run render -- --no-voice`.

Se o cliente não reconhecer o atalho do Claude, inclusive no Windows sem suporte a links simbólicos, abra `.agents/skills/hangar-video/SKILL.md` diretamente.
