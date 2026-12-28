# Hangar — app nativo (Expo)

App Android/iPhone que conversa com um servidor Hangar que já está rodando (o backend de
`backend/`). Não sobe servidor próprio. Sem nenhum servidor pareado, o app abre na tela de login;
com um servidor pareado fora do ar, abre na lista de sessões e o servidor continua salvo. Ele só sai
se o token for recusado ou se você removê-lo; sem nenhum servidor restante, o app volta ao login.

## Conectar ao servidor

1. O backend imprime no boot um QR com URL + token (ver `docs/USAGE.md`).
2. No app: **Escanear QR**, ou digitar a URL (`http://<ip-da-lan>:8765` ou o endereço Tailscale) e o token.
3. O token fica no SecureStore do aparelho. Token recusado mostra a causa na tela de login;
   re-pareie pelo QR se ele foi trocado no servidor.

Rede: o app aceita `http` em LAN/VPN (`usesCleartextTraffic` no Android,
`NSAllowsArbitraryLoads` + permissão de rede local no iOS).

## Dependências

O app é um workspace do monorepo e importa `@hangar/core` por `file:../packages/core`.

```bash
(cd mobile && npm install)        # lockfile próprio de mobile/
```

- Não tire `mobile` dos `workspaces` da raiz: o EAS detecta o monorepo por eles e envia o
  `packages/core` junto. Detalhe em `docs/decisoes/instalacao.md` (instalação seletiva).
- O `npm ci` do CI na raiz é seletivo (`@hangar/core`) e **não** instala o app.
- `react-dom` (só para testes de componente) acompanha a versão exata de `react`.

## Traduções

O app usa as mensagens compiladas do core (`@hangar/core/src/paraglide/messages` e `runtime`), uma
cópia só, gerada e ignorada pelo git. Os scripts `start`, `android`, `ios`, `test` e `typecheck`
a compilam (`i18n:compile`). No EAS, o hook `eas-build-post-install` a compila antes do bundle; sem
ela o build quebra em `Unable to resolve module .../paraglide/messages`. Não volte a compilar uma
cópia própria no app: o checador de tipos leria as ~3.000 chaves em dobro.

## Perfis de build (`eas.json`)

| Perfil | Para quê | Situação |
|---|---|---|
| `preview` | uso diário: APK Android e iOS ad hoc, instalação interna, sem Metro | caminho de instalação deste README |
| `development` | `developmentClient: true`, carrega o JS do Metro | iPhone sem conta paga: ver "iPhone com Apple ID gratuito" |
| `production` | loja, canal OTA `preview`; no iOS, o único com push (`HANGAR_IOS_PUSH`) e com o Compartilhar (`HANGAR_IOS_SHARE`) e com a entrada pela Apple (`HANGAR_IOS_APPLE`) | só com ok do dono: `eas submit --platform android --id <build>` envia direto à produção da Play, que publica assim que o Google aprova, com a chave em `~/.config/hangar/play-service-account.json` (conta de serviço `eas-submit` do projeto Google Cloud `hangar-play`) |

## Atualizações OTA (EAS Update)

O Release do GitHub e os builds EAS `preview` e `production` recebem o canal `preview`.
Instale primeiro um binário novo com `expo-updates`; o app já instalado sem ele não recebe OTA.
Publique a partir de uma árvore com uma instalação só, a mesma do workflow Mobile OTA:
`rm -rf mobile/node_modules` e, na raiz, `npm ci --workspace=@hangar/core --workspace=mobile`.
A instalação de desenvolvimento (`npm install` em `mobile/`, que os testes usam) somada à da raiz
põe duas cópias do React no bundle, e a OTA quebra ao abrir. O aparelho marca essa atualização
como falha, fica na anterior sem aviso e não a tenta de novo; o `metro.config.js` recusa esse
arranjo (`scripts/single-react.cjs`).
Compile as traduções em `mobile/`: `npm run i18n:compile`.
Publique em `mobile/`: `eas update --channel preview --message "Descrição da correção" --environment preview` (troque ambos para `production` no outro canal).
Uma OTA que o aparelho baixa a cada abertura (`Update available` no logcat de `dev.expo.updates`) e
nunca aplica falhou ao abrir: publique de novo, depois de corrigir, que ela ganha outro ID.
Ao abrir, o app baixa em segundo plano, sem segurar a tela; a correção entra no próximo início completo (feche e abra de novo).
O runtime é uma versão nativa explícita em `expo.runtimeVersion` (`native-3`, no formato `native-N`), independente de `expo.version` e do `VERSION` da raiz. O `expo.version` vira a versão da loja (`CFBundleShortVersionString`): depois que a Apple aprova uma versão, ela fecha para envios, e o build seguinte precisa de uma versão maior.
Mudança de plugin, SDK, dependência ou configuração nativa exige incrementar `native-N` e gerar/instalar um binário novo antes de publicar OTA para esse runtime.
O binário já instalado com runtime anterior (`0.1.0`, `native-2`) não recebe OTA de `native-3`; primeiro instale o novo binário por cima, preservando os dados.
Metro, Expo Go e development client mantêm OTA automática desligada; no GitHub, selecione `Release` para OTA.
Veja publicações, canal e runtime em [Expo → Hangar → Updates](https://expo.dev/accounts/jeffer1312/projects/hangar/updates) ou `eas update:list`.
OTA não renova o perfil Apple gratuito de 7 dias: a assinatura ainda precisa ser renovada.

## Versão

- Versão visível (`app.json` → `expo.version`, mostrada na tela Sobre das configurações) é a da loja, independente do
  `VERSION` da raiz. Muda à mão, quando a loja exige uma maior.
- Número do build (Android `versionCode`, iOS `buildNumber`) mora no servidor EAS
  (`appVersionSource: remote`) e sobe sozinho a cada build `preview` (`autoIncrement`). Android só
  instala por cima um APK com o mesmo pacote (`br.dev.hangar`), a mesma assinatura e número
  igual ou maior.
- A tela Sobre não mostra o número do build: para saber qual binário está instalado, compare
  `appBuildVersion`/`gitCommitHash` do `eas build:list` com
  `adb shell dumpsys package br.dev.hangar | grep version`.
- O pacote Android é `br.dev.hangar`, e o iOS continua `com.hangar.mobile`: o `com.hangar.mobile` da Play
  nasceu em conta pessoal e herdou a exigência de 14 dias de teste fechado mesmo depois de transferido para a
  conta da empresa, e um pacote nunca pode ser reaproveitado na Play. O `runtimeVersion` não subiu na
  troca: o JS é o mesmo, e o app antigo segue recebendo OTA. Quem tem o APK antigo instalado não recebe o
  novo por cima: o `br.dev.hangar` entra como um segundo app, sem os dados do primeiro.
- Não troque o `package`/`bundleIdentifier` para instalar "ao lado": vira outro app, sem os dados.

```bash
(cd mobile && eas build:version:get --platform android --profile preview)
```

## Gerar os binários

### Quando gerar um build (cota do EAS)

O plano gratuito do EAS dá até 15 builds de iOS e 15 de Android por mês (30 no total). Todo build que termina conta,
inclusive o que depois se mostra errado: cancele cedo o que saiu por engano.

- **Sem build:** mudança só de JS/TS, tela, texto ou imagem usada dentro do app. Os binários `preview` e `production`
  recebem pelo OTA do canal `preview`, que o workflow `Mobile OTA` publica a cada merge na `main`
  que mexe em `mobile/`, `packages/core/` ou `messages/` (salvo commit com `[skip ota]`). Sem o segredo `EXPO_TOKEN` o workflow termina verde sem publicar: confira a publicação em `eas update:list` antes de dar a mudança como entregue, e a tela no aparelho pelo OTA ou pelo development client.
- **Com build:** mudou plugin, SDK, dependência nativa, `app.json`, `app.config.ts`, `modules/`,
  permissão ou imagem que o `app.json` aponta (ícone, tela de abertura) (aí sobe o `native-N`), ou a loja precisa de um binário novo (revisão da Apple ou do
  Google, Xcode exigido).
- **Antes do build de loja:** revisão e testes do diff concluídos, o fluxo alterado conferido no
  aparelho e as correções juntas num build só. Nunca dispare com a revisão do diff ainda rodando.
- Saldo do mês: `(cd mobile && eas account:usage jeffer1312 --non-interactive)`.

CLI: `eas-cli` 28.5.0 (o `eas.json` exige `>= 12.0.0`; na 23.2.0 o login da Apple para em "iTunes service key is empty"). Sem instalação global, troque `eas` por `npx eas-cli@28.5.0` nos comandos abaixo. Rode sempre em subshell dentro de
`mobile/`, nunca na raiz: na raiz o CLI não acha o projeto e pode deixar um `app.json` vazio.
O EAS empacota a árvore de trabalho, incluindo alterações em arquivos rastreados ainda
não commitadas. Gere da revisão conferida e registre também o diff: o `gitCommitHash` do
build identifica o HEAD e, sozinho, não identifica alterações locais enviadas.

```bash
(cd mobile && eas build --platform android --profile preview)
(cd mobile && EXPO_NO_CAPABILITY_SYNC=1 eas build --platform ios --profile preview)
```

- **Android**: o keystore mora no servidor Expo e as builds `preview` reutilizam o mesmo, o que
  mantém a atualização por cima. Não há keystore no repositório; não gere outro. O `br.dev.hangar`
  tem keystore próprio, criado pelo EAS no primeiro build dele, e a chave FCM V1 de push
  (`hangar-fcm@hangar-app-push`) ligada nas credenciais desse pacote; o `GOOGLE_SERVICES_JSON` do EAS
  traz os dois pacotes.
- **iOS**: precisa de conta Apple Developer ligada ao projeto EAS, certificado de distribuição e
  perfil ad hoc com o UDID de cada iPhone (`eas device:create`). Criar essas credenciais exige
  login Apple interativo: `(cd mobile && EXPO_NO_CAPABILITY_SYNC=1 eas credentials --platform ios)`, ou o `eas build` acima
  sem `--non-interactive`. Aparelho fora do perfil não instala.
- **Push no iOS**: a chave APNs `3UAGTDY78J` está no EAS, ligada ao `com.hangar.mobile`, e a cópia fica em
  `~/.config/hangar/`. Push Notifications já está ligado no App ID. Se for desligado, ligue de novo no portal da Apple:
  o build com `--non-interactive` não liga capacidade, só refaz o perfil de provisionamento que ela invalidou, e para
  isso precisa de `EXPO_ASC_API_KEY_PATH`, `EXPO_ASC_KEY_ID` e `EXPO_ASC_ISSUER_ID`. Build ou `eas credentials` do iOS em outro perfil leva `EXPO_NO_CAPABILITY_SYNC=1`, senão desliga o push da loja
  ([motivo](../docs/decisoes/frontend.md#push-no-iphone-só-no-build-da-app-store-25122026)).

- **Compartilhar no iOS**: a extensão `com.hangar.mobile.expo-sharing-extension` tem App ID e perfil próprios, e os dois App IDs usam o App Group
  `group.com.hangar.mobile`, já registrados. O Expo cria e liga os dois sozinho, mas só com o login de um Apple ID da equipe; com a chave da App Store Connect ele
  pula essa parte. Para refazer sem gerar build: `(cd mobile && HANGAR_IOS_PUSH=1 HANGAR_IOS_SHARE=1 HANGAR_IOS_APPLE=1 npx eas-cli@28.5.0 credentials:configure-build --platform ios --profile production)`.
  Para só conferir que a extensão compila, rode o **iOS dev build** em Debug com `share` ligado
  ([motivo](../docs/decisoes/frontend.md#compartilhar-para-o-hangar-26122026)).
- **Entrada com a Apple no iOS**: precisa de Sign in with Apple ligado no App ID `com.hangar.mobile`, antes do build de loja. Como no push, o
  build com `--non-interactive` não liga a capacidade: ligue no portal da Apple ou pelo comando acima, com login da equipe. Lá também fica `hangar.dev.br` como remetente de e-mail
  (Services, Sign in with Apple for Email Communication): sem ele, quem esconde o e-mail não recebe os códigos
  ([motivo](../docs/decisoes/frontend.md#entrar-com-a-apple-e-com-o-google-no-iphone-28122026)).

`npx expo export` só prova o bundle JS; não substitui a compilação nativa nem conta como APK.

## iPhone com Apple ID gratuito (sem Mac)

Dev build: instala uma vez e depois cada edição aparece na hora, pelo Metro.

1. GitHub → Actions → **iOS dev build** → *Run workflow*. Baixe o artefato `hangar-dev-ipa`
   (`.ipa` sem assinatura). Rodar de novo só quando mudar dependência nativa ou `app.json`.
2. Instale com o Apple ID gratuito pelo [SideStore](https://sidestore.io) (reassina no próprio
   iPhone pelo Wi-Fi; o pareamento inicial sai de `jitterbugpair`, com o iPhone no USB).
   No iPhone, ligue Ajustes → Privacidade e Segurança → Modo de Desenvolvedor.
3. Na máquina: `(cd mobile && npm start)`. Pelo Tailscale, defina antes
   `REACT_NATIVE_PACKAGER_HOSTNAME=<ip-tailscale-da-máquina>`. No app, abra a URL que o Metro
   mostra.

Limites do Apple ID gratuito: a assinatura vale 7 dias (o SideStore renova), no máximo 3 apps
instalados assim e sem push da Apple (a tela Notificações mostra "indisponíveis").

## Emulador Android com o app de desenvolvimento

O "Hangar Dev" (`com.hangar.mobile.dev`) fica instalado ao lado do app normal e carrega o JS do
Metro de qualquer worktree: mudança só de JavaScript aparece sem compilar nada.

1. Uma vez, e de novo só quando mudar algo nativo (dependência com código nativo, plugin, `app.json`),
   com o emulador aberto: `(cd mobile && HANGAR_DEV_CLIENT=1 npx expo prebuild --clean --platform android && HANGAR_DEV_CLIENT=1 npx expo run:android --variant debug --no-bundler)`.
   O `prebuild` regenera o `android/` com o pacote do Hangar Dev; sem ele, um `android/` antigo instala por cima do app normal.
2. Para testar: `(cd mobile && npm run i18n:compile && npx expo start --dev-client)` e abra o
   "Hangar Dev" no emulador; o servidor da máquina, visto de dentro dele, é `http://10.0.2.2:8765`.
3. Status sem servidor: `EXPO_PUBLIC_STATUS_PREVIEW=http://10.0.2.2:<porta>/status.json` antes do
   `expo start`; as outras máquinas vêm de `peer-<id>.json` na mesma pasta.

## Instalar e atualizar mantendo os dados

- Android: baixe o APK pelo link do build e instale; por cabo,
  `adb install -r <arquivo>.apk`.
- iOS: abra o link interno do build no iPhone registrado.
- Atualizar = instalar o binário novo **por cima** do anterior. Não desinstale nem limpe os dados:
  servidores/token (SecureStore), projeto por máquina, rascunhos, tema, acento e papel de parede
  ficam no armazenamento do app e só sobrevivem à atualização assim.
- Abra sem Metro para conferir que o binário é autossuficiente.

## Verificação

Erros fatais de JavaScript são gravados de forma síncrona no aparelho antes do tratamento
original do React Native. Na próxima abertura, o aviso aponta para **Ajustes > Sobre > Último
erro**, com cópia e compartilhamento do relatório. Mensagens desconhecidas e valores variáveis
são ocultados para não guardar conversa ou credenciais. O relatório conserva rota sem parâmetros,
pilha recebida do runtime, componentes e identificação da atualização; uma pilha ofuscada de
Release precisa do source map do mesmo bundle/OTA para chegar às linhas de origem.
O diário do servidor próprio recebe um resumo na reabertura e só confirma o envio após o aceite
do servidor. O relatório completo continua no aparelho, inclusive sem rede.

A queda do código nativo no iPhone (SIGABRT, erro fatal do Swift) chega pelo MetricKit na abertura
seguinte, às vezes alguns segundos depois dela, e entra no mesmo relatório e no mesmo aviso: tipo da
exceção, sinal, motivo do sistema e a pilha da thread que caiu como `biblioteca+0xdeslocamento`
(para chegar às funções, use o dSYM do mesmo build). O texto da exceção não é guardado, e a
telemetria recebe só `native_crash` com o sinal. Um fatal do JS que termina em abort fica num
relatório só. Vale em binário a partir do `native-8` (`modules/native-crash-report`); o Android não tem.

`npm run typecheck` e `npm test` (em `mobile/`) rodam sob a trava `/tmp/hangar-verificacao.lock`,
compartilhada com as outras sessões da máquina. O typecheck roda uma vez, no fim; testes, só
quando pedidos. Não contorne a trava.

## Fronteira de manutenção

| Parte | Responsabilidade |
|---|---|
| `packages/core` | APIs e destino por servidor, tipos, parser/histórico, formatação, traduções, agrupamento e transições puras da primeira conversa (`firstConversation.ts`) |
| `mobile` | UI Expo/React Native, teclado, permissões, `AppState`, transporte SSE nativo, persistência e recuperação no aparelho |
| Backend | processos dos providers e entrega ao agente; o app chama o servidor existente |
| Desktop Rust | consome a API do backend e os catálogos `messages/*.json`; mantém UI própria e não importa o core TypeScript |

Os stores nativos coordenam conexões, respostas antigas, SecureStore/MMKV, URIs de anexos
e áudio Expo, e não vão para o core.
A criação já usa as transições puras do core; sua execução e persistência ficam no app.

Duplicações concretas ainda presentes, sem refatoração nesta entrega:

- Classificação de recusa definitiva de SSE em `src/net/sse.ts` e `src/stores/chat.ts`.
- Classificação de input recusado em `src/stores/chat.ts` e `src/stores/newConversation.ts`;
  a criação distingue `409`, portanto as regras não são intercambiáveis.
- Validação de opacidade em `src/stores/aparencia.ts` e `src/theme/unistyles.ts`; o tema
  precisa inicializar antes do store.

Esses exemplos foram conferidos no código mobile/core. A fronteira define onde manter cada integração,
sem afirmar que toda regra compartilhável já foi extraída.

## Limitações conhecidas

- Providers: o mínimo previsto para aceitação é Claude e Codex, com e sem terminal. Pi, omp e
  Kimi não têm aceitação registrada no aparelho.
- Voz/ditado dependem dos recursos de áudio configurados no servidor; sem eles, aparecem
  indisponíveis com o motivo.
- iPhone: push só no app da App Store, a partir da 0.1.2; o IPA do SideStore não recebe.
- Board, Canvas e navegador embutido são do desktop, não do app. O app tem terminal real
  para sessões com terminal, com espelho disponível como alternativa explícita.
- Situação de aceitação de cada entrega: `docs/analysis/2026-09-29-mobile-acceptance.md`.
