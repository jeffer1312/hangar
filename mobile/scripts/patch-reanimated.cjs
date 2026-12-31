const { existsSync, readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

// No Android, a animação de uma view que já saiu da tela continuava na fila, e cada SVG desenhado tentava aplicá-la de
// novo: a biblioteca lançava um erro e escrevia a pilha inteira no log, na thread de UI. Medido em 30/12/2026 no aparelho:
// 11.526 erros e 3,8 s de tela parada ao voltar para a lista. É a correção do PR software-mansion/react-native-reanimated#10435,
// publicada na 4.7.1.
const MARK = '// hangar: patch-reanimated';
const FILE = 'android/src/main/java/com/swmansion/reanimated/NativeProxy.kt';

const EDITS = [
  [
    '    @DoNotStrip\n    fun synchronouslyUpdateUIProps(\n',
    `    ${MARK}
    private val getViewExistsMethod by lazy {
        runCatching { mountingManager.javaClass.getMethod("getViewExists", Int::class.javaPrimitiveType) }.getOrNull()
    }

    @DoNotStrip
    fun synchronouslyUpdateUIProps(
`,
  ],
  [
    '                try {\n                    updatePropsSynchronouslyMethod.invoke(mountingManager, viewTag, props)\n',
    `                try {
                    if (getViewExistsMethod?.invoke(mountingManager, viewTag) == false) {
                        return@parse
                    }
                    updatePropsSynchronouslyMethod.invoke(mountingManager, viewTag, props)
`,
  ],
  [
    'Log.w("Reanimated", "synchronouslyUpdateUIProps failed for tag $viewTag", e)',
    'Log.w("Reanimated", "synchronouslyUpdateUIProps failed for tag $viewTag: ${e.cause ?: e}")',
  ],
];

function patchReanimated(mobileDir) {
  let pkg;
  try { pkg = require.resolve('react-native-reanimated/package.json', { paths: [mobileDir] }); } catch { return 'absent'; }
  const file = path.join(path.dirname(pkg), FILE);
  if (!existsSync(file)) throw new Error('patch-reanimated: ' + file + ' não existe mais; revise o ajuste.');
  let source = readFileSync(file, 'utf8');
  if (source.includes(MARK)) return 'already';
  for (const [from, to] of EDITS) {
    // Trecho ausente ou repetido: a versão mudou, e seguir geraria o binário sem a correção.
    if (source.split(from).length !== 2) {
      throw new Error('patch-reanimated: ' + file + ' mudou e o trecho a corrigir não está mais lá; revise o ajuste.');
    }
    source = source.replace(from, () => to);
  }
  writeFileSync(file, source);
  return 'patched';
}

if (require.main === module) console.log('patch-reanimated: ' + patchReanimated(path.resolve(__dirname, '..')));
