require('./src/net/appStart');
const { requireOptionalNativeModule } = require('expo');
const { Platform } = require('react-native');
const Constants = require('expo-constants').default;
const Updates = require('expo-updates');
const { installFatalErrorCapture, installNativeCrashCapture } = require('./src/net/fatalErrors');

const fatalMetadata = {
  platform: Platform.OS,
  // A do binário, a mesma que o iOS informa na queda nativa; a do `expoConfig` muda com a OTA.
  version: requireOptionalNativeModule('ExponentConstants')?.manifest?.version ?? Constants.expoConfig?.version,
  runtime: typeof Constants.expoConfig?.runtimeVersion === 'string' ? Constants.expoConfig.runtimeVersion : undefined,
  updateId: Updates.updateId ?? undefined,
  embedded: Updates.isEmbeddedLaunch,
};
installFatalErrorCapture({
  errorUtils: globalThis.ErrorUtils,
  exceptions: require('react-native/Libraries/Core/ExceptionsManager').default,
  registerExceptionListener: globalThis.RN$registerExceptionListener,
  metadata: fatalMetadata,
});
// A queda nativa (SIGABRT…) chega do iOS na abertura seguinte; binário sem o módulo dá null e nada muda.
installNativeCrashCapture(require('./modules/native-crash-report').default, fatalMetadata);

// Define o idioma antes de qualquer import do `@hangar/core` (como draftAttachments/servers) para o outro idioma não ser parseado no boot.
require('./src/net/bootstrapLocale').bootstrapLocale();

// Antes de qualquer tela ou store ler os endereços guardados.
require('./src/chat/draftAttachments').relocateStoredFiles();

// Inicia a leitura do cofre de servidores em paralelo ao carregamento das rotas do Router.
const { useServers } = require('./src/stores/servers');
void useServers.getState().load();

// O Router carrega as telas; a captura precisa estar pronta antes de qualquer uma delas.
require('expo-router/entry');
