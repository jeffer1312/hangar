const { withEntitlementsPlist } = require('expo/config-plugins');

// O Expo pede a permissão da entrada com a Apple só por o expo-apple-authentication estar instalado, e o IPA do SideStore,
// reassinado com Apple ID gratuito, não pode tê-la. Os plugins automáticos entram depois dos nossos, e o mod registrado
// por último roda primeiro: aqui ela já está lá para ser tirada.
module.exports = (config) => withEntitlementsPlist(config, (cfg) => {
  delete cfg.modResults['com.apple.developer.applesignin'];
  return cfg;
});
