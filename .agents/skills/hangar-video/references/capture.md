# Gravação e catálogo

Comece pelo [catálogo](../../../../site/tools/video/catalog.json) e pelo [guia do site](../../../../site/README.md#regravar-vídeos). A duração é a da fonte, em segundos, e `safe` é a área de trabalho permitida em pixels. Versão nula significa desconhecida. Confira se a ação ainda corresponde ao app. Veja o trecho completo, inclusive transições. O catálogo restringe um recorte, não detecta dados sensíveis.

## Desktop nativo no Linux com Hyprland

O [gravador](../../../../site/tools/record/record.sh) abre uma nova janela no monitor ativo, em configuração isolada, com dados de demonstração do [servidor local](../../../../site/tools/record/live.py). Use uma área de trabalho livre. Confira o binário `hangar-native` ou defina `HANGAR_NATIVE_BIN`, a área lógica do monitor, Python 3, jq, curl, grim, wf-recorder e as ferramentas do guia do site. Não dirija uma sessão pessoal.

Num terminal da raiz, se não houver uma instância de demonstração em 127.0.0.1:47123, rode `python3 site/tools/record/live.py`. Em outro terminal, também na raiz:

```sh
mkdir -p site/tools/video/local
export HANGAR_RECORD_OUT="$(mktemp -d "$PWD/site/tools/video/local/take-XXXXXXXX")"
site/tools/record/record.sh agents 15 1 pt
site/tools/record/enc.sh agents pt
```

Pare só o servidor temporário que você abriu. O resultado é `agents-pt.mp4` na pasta nova. Use a tabela do site para os parâmetros de `ask`, `pair` e `orq`. O script verifica o fim dos passos e a duração. Se a ação não estiver disponível, prepare um projeto de demonstração, grave a janela do app num perfil isolado e confira o resultado antes de legendar.

## Outras superfícies

- **Windows e macOS** — capture a janela do Hangar em um perfil de demonstração, com OBS ou gravador do sistema. O script de Hyprland não funciona nessas plataformas.
- **Android** — use emulador dedicado e o fluxo da cena `phone` do guia do site. Grave com `adb -s <emulador> shell screenrecord /sdcard/tomada.mp4`, pare com Ctrl+C e use `adb -s <emulador> pull /sdcard/tomada.mp4 site/tools/video/local/`. Não limpe os dados do aparelho pessoal.
- **iPhone** — grave pelo sistema em aparelho de demonstração, com notificações desativadas. No simulador dedicado use `xcrun simctl io booted recordVideo site/tools/video/local/tomada.mp4` e pare com Ctrl+C.
- **Web** — use o navegador da sessão do Hangar para preparar e conferir a interação. Para mostrar o navegador junto do chat, grave a janela do desktop inteiro, não só a página.

## Adicionar uma tomada

1. Guarde a fonte em `site/tools/video/local/`, ignorada pelo Git. Use `ffprobe -v error -select_streams v:0 -show_entries stream=width,height,duration:format=duration -of json ARQUIVO`. Normalize a orientação de gravações de celular antes de medir se houver metadados de rotação.
2. Copie o catálogo para `local/catalog.json` e registre um identificador novo com arquivo relativo à raiz, plataforma, idioma, versão, duração e área segura. Exclua nomes, endereços, credenciais, abas alheias, notificações e rodapés pessoais. Se o dado atravessar a área útil, descarte a tomada e regrave com dados fictícios.
3. Use o identificador no roteiro e passe `--catalog local/catalog.json`. Para compartilhar mídia, só versione tomadas de demonstração sanitizadas e autorizadas. `site/media` é publicado no site. Nunca coloque ali material bruto, narrações ou uma trilha para uso local.
