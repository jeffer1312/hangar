const { withMainActivity } = require('expo/config-plugins');

const ANCHOR = '    super.onCreate(null)\n';
// O Android recria a tela com o pedido que a abriu: sem isto, reabrir pelos Recentes traria de volta um
// compartilhamento já entregue. Antes do super, onde o expo-sharing lê o pedido e o troca por hangar://expo-sharing.
const DROP = `    // hangar: withoutStaleShare
    val reopened = savedInstanceState != null || intent.flags and android.content.Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
    if (reopened && (intent.action?.startsWith(android.content.Intent.ACTION_SEND) == true || intent.data?.host == "expo-sharing")) {
      intent = android.content.Intent(android.content.Intent.ACTION_MAIN)
    }
`;

module.exports = (config) => withMainActivity(config, (cfg) => {
  const { language, contents } = cfg.modResults;
  if (contents.includes('// hangar: withoutStaleShare')) return cfg;
  if (language !== 'kt' || !contents.includes(ANCHOR)) throw new Error('withoutStaleShare: super.onCreate(null) não encontrado na MainActivity');
  cfg.modResults.contents = contents.replace(ANCHOR, () => DROP + ANCHOR);
  return cfg;
});
