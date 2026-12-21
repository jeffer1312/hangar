# Montagem reproduzível

Os comandos abaixo partem da raiz do checkout. Mantenha o Node de `.node-version`, npm e FFmpeg com libx264 e ffprobe no PATH. O pacote tem lockfile próprio. Não precisa instalar o app para montar com os clipes já versionados.

```sh
npm --prefix site/tools/video ci
npm --prefix site/tools/video run preview
npm --prefix site/tools/video run render -- --no-voice
```

O primeiro comando instala as dependências locais. O Remotion pode baixar o Chrome Headless Shell ao abrir uma composição pela primeira vez. Em máquina sem esse acesso, forneça um executável de Chrome compatível em `VIDEO_BROWSER`. Falha na abertura interrompe antes da síntese. Rode o exemplo sem credenciais.

A prévia sai em meia resolução. A exportação gera `horizontal.mp4` e `vertical.mp4` em 1920×1080 e 1080×1920, H.264, 30 fps. Cada execução cria uma pasta nova em `site/tools/video/out/` e imprime os caminhos. O áudio é AAC quando fornecido. Sem voz nem música, o vídeo é silencioso. O exemplo tem duas tomadas de 5 s e um fecho de 3 s.

## Roteiro e tomadas

Copie [desktop.json](../../../../site/tools/video/examples/desktop.json) para um arquivo novo em `site/tools/video/local/` e edite a cópia. O roteiro é uma lista em ordem de exibição. Para cada cena:

- `clip` é um identificador do [catálogo](../../../../site/tools/video/catalog.json). O campo `file` do catálogo é relativo à raiz do checkout. Use um arquivo de vídeo local com a orientação já aplicada.
- `start` é o início no arquivo, em segundos. `duration` é o tempo exibido em segundos, arredondado ao quadro. O exemplo usa velocidade normal. Não prolongue a cena além do material disponível.
- `safe`, `horizontal` e `vertical` usam `[x, y, largura, altura]` em pixels da fonte, a partir do canto superior esquerdo. Os dois recortes devem caber inteiros em `safe`. Deixe folga para o zoom. O áudio original é descartado.
- `title` tem uma ou duas linhas curtas. A segunda recebe destaque. `captions` contém trechos da narração na grafia que aparece na tela. Com síntese, as quebras seguem o alinhamento da voz. Sem síntese, inclusive com locução local, o tempo é dividido igualmente entre os trechos. Ajuste o roteiro ao áudio. O encerramento automático tem marca e site, sem fala sintetizada.

```sh
npm --prefix site/tools/video run preview -- --story local/meu-video.json --catalog local/catalog.json
```

Os argumentos `--story` e `--catalog` partem de `site/tools/video/`. Use os mesmos argumentos no render. Omita `--catalog` para o catálogo padrão. Confira duração, clipe e privacidade antes de fazer uma tomada chegar ao catálogo compartilhado.

## Remotion e HyperFrames

O [modelo do Remotion](../../../../site/tools/video/templates/film.jsx) organiza a sequência, movimento, cor, legenda e recorte por formato. Para alterar apenas um episódio, prefira um roteiro próprio. Não transforme uma exceção em troca de identidade para todos.

Para uma animação HTML com HyperFrames, use um projeto isolado em `site/tools/video/local/`. No diretório dessa composição, com a CLI disponível, rode `npx hyperframes render --output cena.mp4`. Confira o arquivo, meça com ffprobe e cadastre o clipe como qualquer outra fonte local. Deixe título e legenda para a montagem final. O modelo padrão não exige HyperFrames. Material ilustrado não comprova a execução de uma ação no app.

## Voz e trilha

### Lia natural, a voz padrão

O comando `render` lê o perfil pessoal de `$XDG_CONFIG_HOME/hangar/video/voz-padrao.json` (por padrão, `~/.config/hangar/video/voz-padrao.json`). A chave `perfil` é relativa a essa pasta. O WAV é relativo ao arquivo de perfil. A voz aprovada é Lia natural, sintética e original, gerada pelo VoxCPM2. Nunca grave o perfil, a referência ou as credenciais no Git. Não sobrescreva as vozes anteriores.

Para entregar um vídeo narrado, use a primeira linha com o texto aprovado. A segunda usa apenas falas salvas e falha se alguma faltar, sem alocar GPU.

```sh
npm --prefix site/tools/video run render -- --story local/meu-video.json --lia
npm --prefix site/tools/video run render -- --story local/meu-video.json --lia --cache-only
```

Sem opção de voz, `render` usa a Lia quando o perfil está configurado. Em máquinas sem configuração, mantém a exportação sem narração e avisa. Com `--lia`, se faltar o perfil ou o WAV, recupere a cópia privada da voz antes de narrar. Não substitua a Lia por outra voz automaticamente. Para música sem locução, combine `--no-voice` e `--music`. A prévia não sintetiza falas.

O render aplica o dicionário de pronúncia da Lia junto ao do projeto, preservando a grafia nas legendas. Use uma frase ou oração completa por trecho de `captions`. Ajuste a interpretação pela redação e confira no áudio se houve palavras extras, finais cortados ou pronúncias estranhas. Não altere tom, formantes, ritmo ou velocidade. Nivele o volume e ajuste só as pausas. O estilo `calmo` ou `animado` pertence à Thalia.

Para uma composição própria fora do modelo, importe `loadLia` de `site/tools/video/scripts/voxcpm.mjs`. A chamada `await loadLia().synthesize([{ text: 'Abra o Hangar.' }])` recebe texto na grafia original e devolve os caminhos dos WAVs em ordem. Passe `{ cacheOnly: true }` como segundo argumento de `synthesize` para impedir qualquer síntese nova.

### Escolhas de narração

| Opção | Quando usar | Custo e requisitos |
|---|---|---|
| `--lia` (VoxCPM2) | Padrão pessoal em pt-BR | Envia a referência e as falas novas à VM temporária do Colab e usa a cota de GPU |
| `--voice` (ElevenLabs, Ana Alice) | Peça já aprovada nessa voz, ou quando a legenda precisa seguir cada palavra | Cobra por caractere na conta ElevenLabs; exige `ELEVENLABS_API_KEY` |
| `--omnivoice thalia` (OmniVoice no Google Colab) | Somente quando pedirem Thalia | GPU do Colab por alguns minutos; exige a CLI `colab` logada |

- Voz opcional da ElevenLabs: execute `npm --prefix site/tools/video run render -- --voice` só depois de autorizar a síntese do roteiro. A [API com alinhamento](https://elevenlabs.io/docs/api-reference/text-to-speech/convert-with-timestamps) recebe o texto de cada cena. A mesma faixa serve aos dois formatos. Uma nova execução com essa opção pode cobrar de novo. Não repita automaticamente após erro.
- Cada pessoa disponibiliza a própria `ELEVENLABS_API_KEY` no ambiente do processo pela gestão de segredos local. Nunca solicite o valor pelo chat, imprima o ambiente ou grave credenciais no projeto. Não inclua a chave em argumentos, arquivos de exemplo, saída ou pacote. Para limitar a chave ao processo de voz, instale as dependências sem ela e injete-a só no comando final. Uma prévia com `--voice` é recusada.
- Referência de voz Ana Alice, modelo `eleven_multilingual_v2`, idioma pt. Acesso varia por conta. Permita `VIDEO_VOICE_ID` e `VIDEO_VOICE_MODEL` compatíveis. Valide uma nova pronúncia em trecho curto antes da série. Se faltar alinhamento ou a duração exceder a cena, a execução falha. Revise os MP3 já gerados em `out/` antes de decidir refazer. Para reaproveitá-los, monte uma única faixa local com os silêncios do roteiro e use `--narration`.
- Voz OmniVoice: `npm --prefix site/tools/video run render -- --story local/meu-video.json --omnivoice thalia --style calmo`. A voz e os estilos estão em [voices.json](../../../../site/tools/video/voices.json). `--style` vale para as cenas sem `style` próprio; uma cena pode trazer `"style": "animado"` no roteiro. Use `calmo` em tutorial e passo a passo, e `animado` em apresentação e novidade. O clone copia a entonação da referência, que é entusiasmada; o OmniVoice não tem controle de emoção, então o `calmo` pede tom grave (`instruct`) e troca as exclamações por ponto na entrada da voz. Para mudar o tom, edite o estilo e valide num trecho curto antes da série.
- Cada trecho de `captions` vira uma fala separada, com a pronúncia aprovada aplicada. A legenda troca quando a fala anterior termina, com uma pausa maior depois de ponto. Corte as legendas em fim de frase ou de oração: uma frase partida no meio perde a entonação contínua. Se alguma fala exceder a cena, a execução lista todas as cenas a alongar. As falas ficam em `~/.cache/hangar/video/voice-cache/` (ou sob `XDG_CACHE_HOME`), fora do checkout e compartilhadas entre as cópias de trabalho, chaveadas pelo texto e pelo estilo: repetir depois de ajustar durações não liga a GPU, e só o texto alterado é sintetizado de novo. Ao lado de cada WAV fica um `.json` com o texto falado, o estilo e o motor, para consultar o histórico sem ouvir arquivo por arquivo. Falas geradas antes dessa mudança ficaram em `site/tools/video/out/voice-cache/` de cada cópia: copie os WAVs para o lugar novo (`cp -n`) para não pagar a GPU de novo.
- O Colab só é acionado quando faltam falas no cache. A chave da Lia inclui a referência, o texto falado, o modelo, os parâmetros e o código de síntese. Tanto a Lia quanto a Thalia encerram a própria GPU ao terminar, inclusive em erro ou Ctrl+C. Na próxima síntese, a ferramenta também tenta encerrar sessões nomeadas de narração desta máquina quando o processo responsável já terminou. Uma GPU sem nome nunca é encerrada automaticamente. Se houver falha no encerramento, confira `colab sessions` na conta usada e identifique a sessão exata antes de desligá-la. Nunca interrompa uma geração de outra sessão.
- Conta extra do Colab: rode `npm --prefix site/tools/video run colab-login -- <nome>` e aprove no navegador com a outra conta Google. A credencial fica em `~/.config/hangar/video/colab/<nome>/` (ou sob `XDG_CONFIG_HOME`), fora do checkout, e as contas extras entram em ordem alfabética depois da padrão. Nunca copie essa pasta para o projeto nem imprima o conteúdo.
- Crédito obrigatório da voz Thalia (CC BY 4.0): coloque na descrição ou nos créditos da publicação o texto do campo `credit` em [voices.json](../../../../site/tools/video/voices.json), que o render também imprime. A licença do modelo OmniVoice foi aceita para vídeos de apresentação e tutoriais do projeto.
- Para áudio próprio, coloque os arquivos autorizados em `site/tools/video/local/`. Os caminhos de mídia partem da raiz. As opções de música e locução local funcionam separadas e juntas. A locução local é uma faixa contínua a partir de zero e substitui a síntese.

```sh
npm --prefix site/tools/video run render -- --narration site/tools/video/local/voz.wav --music site/tools/video/local/trilha.mp3
```

Use música instrumental com espaço para a voz. Sob a voz, a trilha fica 12 dB abaixo por padrão; ajuste com `--music-below 8` (mais alta) ou `--music-below 18` (mais baixa), de 0 a 40. Referência da série: [Cat Walk, de Arulo](https://mixkit.co/free-stock-music/), faixa 371. Confirme a [licença](https://mixkit.co/license/) para o canal, guarde a origem e não redistribua o MP3 no Git. O modelo repete a trilha curta, suaviza as pontas e reduz o volume durante a fala. Confira a emenda e a inteligibilidade.

## Entrega

Inspecione cada arquivo com `ffprobe -v error -show_entries stream=codec_name,width,height,duration,nb_frames -of json ARQUIVO`. Veja abertura, interações, maior zoom, transições e fecho. Use `ffmpeg -ss SEGUNDOS -i ARQUIVO -frames:v 1 quadro.png` em uma pasta local de produção. Confira o áudio com `ffmpeg -i ARQUIVO -vn -af ebur128=peak=true -f null -` se houver faixa. Uma medição de nível não confirma a pronúncia. Informe o que foi ouvido ou só medido. Não publique nem substitua versões aprovadas por conta própria.
