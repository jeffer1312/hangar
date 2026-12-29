// @ts-check
const fs = require('node:fs');
const path = require('node:path');
const { getDefaultConfig } = require('expo/metro-config');
const { generateTerminalDocument, watchTerminalDocument } = require('./scripts/build-terminal-document.cjs');
const { generateMobileMessages, watchMobileMessages } = require('./scripts/build-mobile-messages.cjs');
const { assertSingleReact } = require('./scripts/single-react.cjs');
assertSingleReact(__dirname);
generateTerminalDocument();
generateMobileMessages();
if (process.env.NODE_ENV !== 'production') {
  const terminalObserver = watchTerminalDocument();
  const messagesObserver = watchMobileMessages();
  process.once('exit', () => {
    terminalObserver.close();
    messagesObserver.close();
  });
}

const raiz = path.resolve(__dirname, '..');

// No Linux o /tmp costuma ser RAM, e o cache do Metro é grande. O Expo lê o os.tmpdir() ao criar a configuração e
// de novo ao limpar o cache, por isso muda o temporário, e não só a pasta. No CI fica o padrão, que o workflow pode guardar.
if (process.platform === 'linux' && !process.env.CI) process.env.TMPDIR ||= '/var/tmp';

/** @type {import('expo/metro-config').MetroConfig} */
const config = getDefaultConfig(__dirname);

// O app NÃO é workspace da raiz (quem instala o Hangar não pode baixar o toolchain do RN), então a
// detecção automática de monorepo do Expo não vale aqui: sem estas duas linhas o Metro não vigia
// nem resolve o `@hangar/core`, que mora fora de mobile/ e entra por `file:`.
config.watchFolders = [path.resolve(raiz, 'packages/core')];
config.resolver.nodeModulesPaths = [
  path.resolve(__dirname, 'node_modules'),
  path.resolve(raiz, 'node_modules'),
];
// O npm deixa o expo-modules-core dentro de expo/node_modules (o reanimated exige um worklets mais
// novo que o aceito por ele, e o conflito impede subir o pacote), mas expo-audio e outros o importam
// direto. O mesmo caminho está nos `paths` do tsconfig.
config.resolver.extraNodeModules = {
  'expo-modules-core': path.resolve(__dirname, 'node_modules/expo/node_modules/expo-modules-core'),
};

// No bundle do celular, redireciona as mensagens do Paraglide para o dicionário JSON sob demanda,
// preservando os tipos (.d.ts) e os testes do core no Paraglide original.
/** @param {string} p */
const realOrResolved = (p) => { try { return fs.realpathSync(p); } catch { return path.resolve(p); } };
const paraglideMessagesFile = path.join(realOrResolved(raiz), 'packages/core/src/paraglide/messages.js');
const mobileMessagesFile = path.resolve(__dirname, 'scripts/mobileMessages.js');
const prevResolveRequest = config.resolver.resolveRequest;
config.resolver.resolveRequest = (context, moduleName, platform) => {
  const resolved = prevResolveRequest
    ? prevResolveRequest(context, moduleName, platform)
    : context.resolveRequest(context, moduleName, platform);
  if (
    resolved
    && resolved.type === 'sourceFile'
    && path.basename(resolved.filePath) === 'messages.js'
    && realOrResolved(resolved.filePath) === paraglideMessagesFile
  ) {
    return { type: 'sourceFile', filePath: mobileMessagesFile };
  }
  return resolved;
};

module.exports = config;
