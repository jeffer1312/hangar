# Montagem reproduzível

Os comandos abaixo partem da raiz do checkout. Mantenha o Node de `.node-version`, npm e FFmpeg com libx264 e ffprobe no PATH. O pacote tem lockfile próprio. Não precisa instalar o app para montar com os clipes já versionados.

```sh
npm --prefix site/tools/video ci
npm --prefix site/tools/video run preview
npm --prefix site/tools/video run render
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

Há duas vozes sintetizadas. Escolha uma por execução, só depois de autorizar a síntese do roteiro:

| Opção | Quando usar | Custo e requisitos |
|---|---|---|
| `--voice` (ElevenLabs, Ana Alice) | Peça já aprovada nessa voz, ou quando a legenda precisa seguir cada palavra | Cobra por caractere na conta ElevenLabs; exige `ELEVENLABS_API_KEY` |
| `--omnivoice thalia` (OmniVoice no Google Colab) | Tutoriais e séries longas, revisões frequentes, sem chave paga | GPU do Colab por alguns minutos; exige a CLI `colab` logada |

- Voz opcional da ElevenLabs: execute `npm --prefix site/tools/video run render -- --voice` só depois de autorizar a síntese do roteiro. A [API com alinhamento](https://elevenlabs.io/docs/api-reference/text-to-speech/convert-with-timestamps) recebe o texto de cada cena. A mesma faixa serve aos dois formatos. Uma nova execução com essa opção pode cobrar de novo. Não repita automaticamente após erro.
- Cada pessoa disponibiliza a própria `ELEVENLABS_API_KEY` no ambiente do processo pela gestão de segredos local. Nunca solicite o valor pelo chat, imprima o ambiente ou grave credenciais no projeto. Não inclua a chave em argumentos, arquivos de exemplo, saída ou pacote. Para limitar a chave ao processo de voz, instale as dependências sem ela e injete-a só no comando final. Uma prévia com `--voice` é recusada.
- Referência de voz Ana Alice, modelo `eleven_multilingual_v2`, idioma pt. Acesso varia por conta. Permita `VIDEO_VOICE_ID` e `VIDEO_VOICE_MODEL` compatíveis. Valide uma nova pronúncia em trecho curto antes da série. Se faltar alinhamento ou a duração exceder a cena, a execução falha. Revise os MP3 já gerados em `out/` antes de decidir refazer. Para reaproveitá-los, monte uma única faixa local com os silêncios do roteiro e use `--narration`.
- Voz OmniVoice: `npm --prefix site/tools/video run render -- --story local/meu-video.json --omnivoice thalia --style calmo`. A voz e os estilos estão em [voices.json](../../../../site/tools/video/voices.json). `--style` vale para as cenas sem `style` próprio; uma cena pode trazer `"style": "animado"` no roteiro. Use `calmo` em tutorial e passo a passo, e `animado` em apresentação e novidade. O clone copia a entonação da referência, que é entusiasmada; o OmniVoice não tem controle de emoção, então o `calmo` pede tom grave (`instruct`) e troca as exclamações por ponto na entrada da voz. Para mudar o tom, edite o estilo e valide num trecho curto antes da série.
- Cada trecho de `captions` vira uma fala separada, com a pronúncia aprovada aplicada. A legenda troca quando a fala anterior termina, com uma pausa maior depois de ponto. Corte as legendas em fim de frase ou de oração: uma frase partida no meio perde a entonação contínua. Se alguma fala exceder a cena, a execução lista todas as cenas a alongar. As falas ficam em `site/tools/video/out/voice-cache/`, chaveadas pelo texto e pelo estilo: repetir depois de ajustar durações não liga a GPU, e só o texto alterado é sintetizado de novo.
- A GPU liga só quando falta alguma fala no cache e é desligada no fim, inclusive em erro ou Ctrl+C. Antes de ligar, a ferramenta desliga a sobra de uma execução interrompida nesta máquina e avisa sobre outras sessões com GPU. Tenta L4, G4 e T4 na conta padrão do `colab` e passa à conta seguinte quando falta vaga ou saldo (mínimo de 2 unidades). Na referência medida, 30 falas curtas custaram 0,14 unidade numa L4; a espera vai de 3 a 10 minutos, quase toda na alocação da máquina e na instalação. Confira depois com `colab sessions`. Se uma execução for morta à força, rode `colab stop -s <nome>` com o nome `hangar-voz-…` impresso.
- Conta extra do Colab: rode `npm --prefix site/tools/video run colab-login -- <nome>` e aprove no navegador com a outra conta Google. A credencial fica em `~/.config/hangar/video/colab/<nome>/` (ou sob `XDG_CONFIG_HOME`), fora do checkout, e as contas extras entram em ordem alfabética depois da padrão. Nunca copie essa pasta para o projeto nem imprima o conteúdo.
- Crédito obrigatório da voz Thalia (CC BY 4.0): coloque na descrição ou nos créditos da publicação o texto do campo `credit` em [voices.json](../../../../site/tools/video/voices.json), que o render também imprime. A licença do modelo OmniVoice foi aceita para vídeos de apresentação e tutoriais do projeto.
- Para áudio próprio, coloque os arquivos autorizados em `site/tools/video/local/`. Os caminhos de mídia partem da raiz. As opções de música e locução local funcionam separadas e juntas. A locução local é uma faixa contínua a partir de zero e substitui a síntese.

```sh
npm --prefix site/tools/video run render -- --narration site/tools/video/local/voz.wav --music site/tools/video/local/trilha.mp3
```

Use música instrumental com espaço para a voz. Sob a voz, a trilha fica 12 dB abaixo por padrão; ajuste com `--music-volume -8` (mais alta) ou `--music-volume -18` (mais baixa), de -40 a 0. Referência da série: [Cat Walk, de Arulo](https://mixkit.co/free-stock-music/), faixa 371. Confirme a [licença](https://mixkit.co/license/) para o canal, guarde a origem e não redistribua o MP3 no Git. O modelo repete a trilha curta, suaviza as pontas e reduz o volume durante a fala. Confira a emenda e a inteligibilidade.

## Entrega

Inspecione cada arquivo com `ffprobe -v error -show_entries stream=codec_name,width,height,duration,nb_frames -of json ARQUIVO`. Veja abertura, interações, maior zoom, transições e fecho. Use `ffmpeg -ss SEGUNDOS -i ARQUIVO -frames:v 1 quadro.png` em uma pasta local de produção. Confira o áudio com `ffmpeg -i ARQUIVO -vn -af ebur128=peak=true -f null -` se houver faixa. Uma medição de nível não confirma a pronúncia. Informe o que foi ouvido ou só medido. Não publique nem substitua versões aprovadas por conta própria.
