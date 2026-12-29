// Dicionário JSON por idioma carregado sob demanda no bundle do celular (Metro).
const runtime = require('@hangar/core/src/paraglide/runtime');
const { createMobileMessages } = require('./mobileMessagesRuntime');

module.exports = createMobileMessages({
  // Lê a ligação viva: `overwriteGetLocale` reatribui `runtime.getLocale` depois da carga do módulo.
  getLocale: () => runtime.getLocale(),
  // Cada require fica no próprio ramo: o idioma fora de uso não é parseado na RAM.
  loadLocale: (locale) => (locale === 'pt' ? require('./pt.generated.json') : require('./en.generated.json')),
});
