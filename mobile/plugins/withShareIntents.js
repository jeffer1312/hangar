const { withMainActivity } = require('expo/config-plugins');

const MARK = '// hangar: withShareIntents';
const CREATE = '    super.onCreate(null)\n';
const MEMBERS = '  /**\n   * Returns the name of the main component';
// O Android recria a tela com o pedido que a abriu: sem isto, reabrir pelos Recentes traria de volta um
// compartilhamento já entregue. Antes do super, onde o expo-sharing lê o pedido e o troca por hangar://expo-sharing.
const ON_CREATE = `    ${MARK}
    val reopened = savedInstanceState != null || intent.flags and android.content.Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
    if (reopened && (intent.action?.startsWith(android.content.Intent.ACTION_SEND) == true || intent.data?.host == "expo-sharing")) {
      intent = android.content.Intent(android.content.Intent.ACTION_MAIN)
    }
    typeTextFile(intent)
`;
// Em text/plain o expo-sharing só lê o texto e perde o arquivo .txt; com outro tipo ele lê o arquivo.
const HELPERS = `  override fun onNewIntent(intent: android.content.Intent) {
    typeTextFile(intent)
    super.onNewIntent(intent)
  }

  private fun typeTextFile(intent: android.content.Intent) {
    if (intent.action == android.content.Intent.ACTION_SEND && intent.type == "text/plain" &&
        intent.hasExtra(android.content.Intent.EXTRA_STREAM) && intent.getStringExtra(android.content.Intent.EXTRA_TEXT).isNullOrBlank()) {
      intent.type = "application/octet-stream"
    }
  }

`;

module.exports = (config) => withMainActivity(config, (cfg) => {
  const { language, contents } = cfg.modResults;
  if (contents.includes(MARK)) return cfg;
  if (language !== 'kt' || !contents.includes(CREATE) || !contents.includes(MEMBERS) || contents.includes('fun onNewIntent(')) {
    throw new Error('withShareIntents: a MainActivity não tem o formato esperado');
  }
  cfg.modResults.contents = contents.replace(CREATE, () => ON_CREATE + CREATE).replace(MEMBERS, () => HELPERS + MEMBERS);
  return cfg;
});
