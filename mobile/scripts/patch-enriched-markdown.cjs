const { existsSync, readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

// No Android, o texto formatado registra um aviso de layout na janela e só tentava tirá-lo depois de sair dela,
// quando `viewTreeObserver` já é outro: o aviso ficava na janela e segurava a conversa fechada inteira na memória
// (medido em 28/12/2026: 129 views por visita, 30 mil num dia de uso). É a correção do PR
// software-mansion/enriched-markdown#731, publicada na 1.1.0, que traz mudança visual e pede binário novo no JS.
const MARK = '// hangar: patch-enriched-markdown';
const DIR = 'android/src/main/java/com/swmansion/enriched/markdown/accessibility/';

const EDITS = [
  [
    'MarkdownAccessibilityHelper.kt',
    '  private fun removePendingLayoutListener() {\n',
    `  ${MARK}\n  fun cleanup() {\n    removePendingLayoutListener()\n  }\n\n  private fun removePendingLayoutListener() {\n`,
  ],
  [
    'AccessibleMarkdownTextView.kt',
    '      accessibilityHelper.onFocusChanged(gainFocus, direction, previouslyFocusedRect)\n    }\n',
    `      accessibilityHelper.onFocusChanged(gainFocus, direction, previouslyFocusedRect)
    }

    ${MARK}
    override fun onDetachedFromWindow() {
      // Before super: the window's observer is only reachable while the view is attached.
      accessibilityHelper.cleanup()
      super.onDetachedFromWindow()
    }
`,
  ],
];

function patchEnrichedMarkdown(mobileDir) {
  let pkg;
  try { pkg = require.resolve('react-native-enriched-markdown/package.json', { paths: [mobileDir] }); } catch { return 'absent'; }
  let result = 'already';
  for (const [name, from, to] of EDITS) {
    const file = path.join(path.dirname(pkg), DIR, name);
    if (!existsSync(file)) throw new Error('patch-enriched-markdown: ' + file + ' não existe mais; revise o ajuste.');
    const source = readFileSync(file, 'utf8');
    if (source.includes(MARK)) continue;
    // Trecho ausente ou repetido: a versão mudou, e seguir geraria o binário sem a correção.
    if (source.split(from).length !== 2) {
      throw new Error('patch-enriched-markdown: ' + file + ' mudou e o trecho a corrigir não está mais lá; revise o ajuste.');
    }
    writeFileSync(file, source.replace(from, () => to));
    result = 'patched';
  }
  return result;
}

if (require.main === module) console.log('patch-enriched-markdown: ' + patchEnrichedMarkdown(path.resolve(__dirname, '..')));
