// Substitui os ~21 MB de funções compiladas do Paraglide no bundle do celular (Metro) por um
// dicionário JSON por idioma, parseado sob demanda (só o idioma ativo entra na RAM).
const { getLocale } = require('@hangar/core/src/paraglide/runtime');
const { createMobileMessages } = require('./mobileMessagesRuntime');

module.exports = createMobileMessages({
  getLocale,
  // Cada require fica no próprio ramo: o idioma fora de uso não é parseado na RAM.
  loadLocale: (locale) => (locale === 'pt' ? require('./pt.generated.json') : require('./en.generated.json')),
});
