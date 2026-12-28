# site

Landing page de `hangar.dev.br`: PT em `/`, EN em `/en/`, gerada em `site/public/` (fora do git).
`/codigo` e `email-arcs.png` são dos e-mails do serviço do Connect: o botão "Copiar código" abre a página com o código no `#`.
`/telemetria` e `/en/telemetry` saem de `docs/telemetria.md` a cada build: mudou o doc, publique o site de novo.

## Gerar e ver

```bash
python3 site/build.py
python3 -m http.server -d site/public 8099
```

## Testar

Só quando pedido.

```bash
python3 -m unittest discover site/tests
node --test site/tests/site.test.mjs
```

## Publicar

Uma vez só, antes do primeiro upload: crie o projeto pela API (o `wrangler pages project
create` atual cai no Workers e pede um subdomínio workers.dev) e faça o login do wrangler (o da
`cf` não serve para upload):

```bash
CLOUDFLARE_ACCOUNT_ID=<id da conta> cf pages create --body '{"name":"hangar-site","production_branch":"main"}'
npx --yes wrangler login
```

Depois:

```bash
site/deploy.sh          # prévia (preview.<subdomínio>.pages.dev)
site/deploy.sh main     # produção
```

Não troque o `deploy.sh` por wrangler na raiz: ela é workspace npm e o wrangler recusa.

## Cache

Tudo em `/assets/media/` (vídeos, capas, imagens, `og.png`) sai `immutable` por um ano
(`site/static/_headers`). Arquivo trocado precisa de nome novo.

`site.css`, `site.js` e `motion.js` ganham o hash do conteúdo no nome no build (`asset_name`, em `build.py`) e saem
`immutable` pelas regras `/assets/site.*` e `/assets/motion.*`; o HTML é revalidado a cada visita. Arquivo novo em
`/assets/` fora de `media/` precisa do mesmo tratamento. Endereço que não existe cai no `static/404.html` (sem ele o Pages
responderia com o `index.html` e status 200, e um CSS apagado viraria HTML guardado como imutável).

## Movimento

`src/motion.js` cuida das cenas e do que reage ao mouse; `src/site.js`, do que a página precisa para funcionar (sistema do
visitante, instalação, vídeos, tutoriais). Se o `motion.js` não chegar em 4 s, o `<script>` do `<head>` tira a classe `js`
e tudo aparece parado.

- **Peças:** há uma por agente (`data-tiles`) e ela atravessa a página. Cada `[data-scene]` marca com
  `<i class="slot" data-slot="<agente>">` onde a peça fica, e o `data-mode` diz como ela chega: `float` flutua (o padrão),
  `drop` cai e quica, `dock` encaixa. Agente novo entra em `AGENTS` e `COMMANDS` (`src/strings.py`), no topo e no fecho de
  `src/page.html` e na lista de lugares do topo em `src/site.css` (`.hero [data-slot=…]`).
- **Cenas presas** (topo, dez sessões e máquinas): precisam caber inteiras na tela. Ao mexer nelas, confira em 1339x528,
  390x664 e 375x553. Abaixo de 440 px de altura (520 px em tela estreita) o `site.css` solta as duas últimas, que rolam como
  texto.
- **Vídeos em `[data-solo]`:** toca um por vez, e nenhum durante a rolagem. Vídeo inclinado em 3D derruba os quadros.
- **Reduzir movimento:** nada prende nem se mexe, e tudo já nasce visível.

## Tutoriais que os apps abrem

O menu de ajuda abre `/#tutorials`. Os atalhos usam `/#tutorial-install`,
`/#tutorial-first-chat` e `/#tutorial-connect`. Em inglês, troque `/` por `/en/`.
Preserve esses endereços ao atualizar os vídeos. Publique o site antes de distribuir
os apps com esses atalhos.

As capas, prévias mudas e versões horizontal e vertical ficam em
`site/media/tutorials/`. Ao substituir um vídeo, mude a versão nos nomes dos arquivos
e nas referências de `site/src/page.html`. Confira a duração no cartão. O player escolhe
o formato ao abrir e aguarda o toque para tocar quando a pessoa vem do app.

## Regravar vídeos

Só Linux/Hyprland. Abre janelas na tela de quem grava.

```bash
python3 site/tools/record/live.py &
site/tools/record/record.sh <cena> <segundos> <ctrl-down> <lang>
site/tools/record/enc.sh <cena> <lang>
```

| cena | segundos | ctrl-down |
|---|---|---|
| `agents` | 15 | 1 |
| `ask` | 16 | 1 |
| `pair` | 15 | 1 |
| `orq` | 13 | 4 (seleciona `orq-checkout`, a 4ª linha da lateral) |

- `<lang>` é `en` ou `pt`. A saída fica em `site/tools/record/out/`; copie `<cena>-<lang>.mp4`
  e `.jpg` com nome NOVO (`agents-v2.mp4`/`agents-v2.jpg`) para `site/media/` (EN) ou
  `site/media/pt/` (PT) e troque o `video`/`poster` da cena em `CLIPS` (`site/src/strings.py`,
  posição PT ou EN): o cache `immutable` serviria o vídeo antigo com o nome antigo.
- A janela tem 1600x960 na posição 160,60: o monitor precisa de pelo menos 1760x1020 lógicos
  (tamanho dividido pela escala). `launch.sh` recusa se não couber.
- Variáveis: `HANGAR_RECORD_MONITOR=<nome>` escolhe o monitor (padrão: o focado);
  `HANGAR_RECORD_SIZE`, `HANGAR_RECORD_POS`, `HANGAR_NATIVE_BIN` (padrão: `hangar-native` no
  `PATH`) e `HANGAR_RECORD_OUT` mudam tamanho, posição, binário e pasta de saída.

Os tempos de `agents`, `ask`, do vídeo do celular e de `news-whatsapp` estão escritos no `src/motion.js` (`initHero`, `initFan` e
`initDraftVideo`): regravou um deles, confira lá.

Animações das novidades (`media/news-*.mp4`): build de debug do nativo, aberto com
`HANGAR_NATIVE_PREVIEW=<nome da animação>` na mesma configuração isolada do `launch.sh`, gravando só o quadro
da animação com o `wf-recorder` e cortando um ciclo dela (o `CYCLE` de `desktop-native/src/news/<módulo>.rs`).

Cena do celular (`media/phone-approve-v2.mp4`, cena `phone` do `live.py`, que manda a pergunta como `ask_question` para abrir a folha "Precisa de você"): APK no emulador sem janela, entrando por "Endereço e token" em
`http://127.0.0.1:47123` (com `adb reverse tcp:47123 tcp:47123`) e o token do fixture,
gravada com `adb shell screenrecord`. Dados do app limpos (`pm clear`) e `live.py` reiniciado antes de cada
gravação, senão a conversa sai com as respostas da gravação anterior. `phone-ask.webp` e `phone-done.webp` são quadros
desse vídeo, um par por idioma: regravou, tire de novo.

`media/hangar-night.webp` é a foto do hangar sem os estandartes e com o céu transparente; o original
(`hero-hangar-v2.webp`) está no histórico do git.

## Relatórios de falha (`worker/`)

Worker de `hangar.dev.br/api/relatorio`: recebe o relatório do assistente de instalação, guarda no KV por 90 dias e manda
e-mail. Projeto npm próprio (fora dos workspaces da raiz).

Dois tipos de relatório, pelo campo `kind` do corpo:

- **Instalação** (sem `kind`): carimbo `hangar-native/<versão>`, chave `<data>/<uuid>`, limite de 3 por minuto por IP.
- **Diagnóstico** (`kind: "diagnostico"`, o "Reportar problema" das Configurações): o servidor do Hangar envia com o
  carimbo `hangar-server/<versão>`. Chave `diag/<código>` (8 letras de `a-z2-7`), limite próprio de 1 por minuto por IP
  (`DIAG_LIMITER`). Sem gravar no KV (falha ou teto do dia) a resposta é 503, nunca um código que não abre. A resposta
  `201 {id, code, upload}` traz uma senha de uso único (10 min) para o envio do diário inteiro:
  `PUT /api/relatorio/diario` com `x-hangar-stamp`, `x-hangar-code: <código>`, `x-hangar-upload: <senha>` e
  `content-length` até 10 MiB. O corpo (gzip) vai ao KV sem ser aberto, em `diag/<código>/diario.jsonl.gz`.
  Respostas: 201, 403 (carimbo, código ou senha errada/vencida/já usada), 411 (sem `content-length`), 413, 429, 503.
- **Diagnóstico de várias máquinas** ("todas as minhas máquinas"): o primeiro relatório recebe também `group_token`, a
  assinatura do código dele (HMAC com o segredo `GROUP_SECRET`, vale 30 min). As outras máquinas mandam
  `x-hangar-group: <código do primeiro>` e `x-hangar-group-token`; o worker confere sem ler o KV, não cobra o limite
  por IP, limita 7 por minuto por grupo (`GROUP_LIMITER`) e 10 por minuto no total delas (`GROUPS_LIMITER`), e grava
  `diag/<código>` com `group` e a marca `diag/<primeiro>/m/<código>`. Respostas próprias: 400 `grupo` (assinatura
  errada ou vencida) e 429 `grupo-cheio`. As máquinas de um envio: `npx wrangler kv key list --binding REPORTS
  --prefix "diag/<primeiro>/m/" --remote`.

O e-mail do diagnóstico chega com o assunto `[Hangar] diagnóstico <código> · <sistema>`. Para abrir o relatório e baixar o
diário:

```bash
cd site/worker
npx wrangler kv key get --binding REPORTS "diag/<código>" --remote
npx wrangler kv key get --binding REPORTS "diag/<código>/diario.jsonl.gz" --remote > diario.jsonl.gz
```

```bash
cd site/worker && npm ci
npm test            # só quando pedido
npm run check
```

Pré-requisitos para publicar (nada disso está no repositório):

1. Um namespace KV criado na conta; o `id` dele substitui o texto provisório de `kv_namespaces` em `worker/wrangler.jsonc`.
2. Email Sending/Routing ativo para o domínio `hangar.dev.br`, com o endereço de destino já verificado.
3. O segredo `REPORT_TO` (endereço de destino, `wrangler secret put REPORT_TO`) e as rotas `hangar.dev.br/api/relatorio` e
   `hangar.dev.br/api/relatorio/diario` na zona.
4. O segredo `GROUP_SECRET` (valor aleatório longo, `wrangler secret put GROUP_SECRET`). Sem ele o envio de várias
   máquinas não agrupa: só o primeiro relatório sai, e as outras máquinas aparecem como sem suporte.
5. Os limitadores do `wrangler.jsonc` (`LIMITER` 1001, `GLOBAL_LIMITER` 1002, `DIAG_LIMITER` 1003, `DIARY_LIMITER` 1004,
   `GROUP_LIMITER` 1005, `GROUPS_LIMITER` 1006): o deploy os cria.

```bash
cd site/worker && CLOUDFLARE_ACCOUNT_ID=<id da conta> npx wrangler deploy
```
