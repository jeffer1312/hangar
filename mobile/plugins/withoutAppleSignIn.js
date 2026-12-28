const { withEntitlementsPlist } = require('expo/config-plugins');

// O Expo pede a permissão da entrada com a Apple só por o expo-apple-authentication estar instalado, e o IPA do SideStore,
// reassinado com Apple ID gratuito, não pode tê-la. Só o perfil da App Store (eas.json) define HANGAR_IOS_APPLE.
// Os plugins automáticos entram depois dos nossos, e o mod registrado por último roda primeiro.
module.exports = (config) => withEntitlementsPlist(config, (cfg) => {
  if (process.env.HANGAR_IOS_APPLE !== '1') delete cfg.modResults['com.apple.developer.applesignin'];
  return cfg;
});
