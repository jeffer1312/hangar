const { withEntitlementsPlist } = require('expo/config-plugins');

// O expo-notifications pede push no iOS, mas o IPA do SideStore é reassinado com Apple ID gratuito,
// que não tem essa capacidade. Só o perfil da App Store (eas.json) define HANGAR_IOS_PUSH.
// Fica ANTES do expo-notifications no app.json: o mod registrado por último roda primeiro.
module.exports = (config) => withEntitlementsPlist(config, (cfg) => {
  if (process.env.HANGAR_IOS_PUSH !== '1') delete cfg.modResults['aps-environment'];
  return cfg;
});
