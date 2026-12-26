const fs = require('node:fs');
const path = require('node:path');
const { withDangerousMod } = require('expo/config-plugins');

// A folha Compartilhar mostra o nome da extensão, que o expo-sharing deixa como "expo-sharing-extension".
// Fica ANTES do expo-sharing na lista: o mod registrado por último roda primeiro.
module.exports = (config) => withDangerousMod(config, ['ios', (cfg) => {
  const file = path.join(cfg.modRequest.platformProjectRoot, 'expo-sharing-extension', 'Info.plist');
  const source = fs.readFileSync(file, 'utf8');
  const next = source.replace(/(<key>CFBundleDisplayName<\/key>\s*<string>)[^<]*/, (_all, key) => key + cfg.name);
  if (!next.includes(`<string>${cfg.name}</string>`)) throw new Error('withShareExtensionName: CFBundleDisplayName não encontrado em ' + file);
  fs.writeFileSync(file, next);
  return cfg;
}]);
