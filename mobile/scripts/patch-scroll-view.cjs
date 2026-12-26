const { existsSync, readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

// No iPhone, o `keyboardDismissMode="on-drag"` do sistema some com o teclado sem animar a descida; soltar o foco
// anima. O React Native já solta o foco no começo do arrasto no Android: aqui o iPhone passa a fazer o mesmo.
const MARK = '// hangar: patch-scroll-view';
const FILE = 'Libraries/Components/ScrollView/ScrollView.js';

const EDITS = [
  [
    "      Platform.OS === 'android' &&\n      this.props.keyboardDismissMode === 'on-drag'\n",
    "      this.props.keyboardDismissMode === 'on-drag'\n",
  ],
  [
    '      onScrollBeginDrag: this._handleScrollBeginDrag,\n',
    '      ' + MARK + '\n' +
      '      keyboardDismissMode:\n' +
      "        Platform.OS === 'ios' && this.props.keyboardDismissMode === 'on-drag'\n" +
      "          ? 'none'\n" +
      '          : this.props.keyboardDismissMode,\n' +
      '      onScrollBeginDrag: this._handleScrollBeginDrag,\n',
  ],
];

function patchScrollView(mobileDir) {
  let pkg;
  try { pkg = require.resolve('react-native/package.json', { paths: [mobileDir] }); } catch { return 'absent'; }
  const file = path.join(path.dirname(pkg), FILE);
  if (!existsSync(file)) throw new Error('patch-scroll-view: ' + file + ' não existe mais; revise o ajuste.');
  let source = readFileSync(file, 'utf8');
  if (source.includes(MARK)) return 'already';
  for (const [from, to] of EDITS) {
    // Trecho ausente ou repetido: a versão do React Native mudou, e seguir publicaria o app sem o ajuste.
    if (source.split(from).length !== 2) {
      throw new Error('patch-scroll-view: ' + file + ' mudou e o trecho a ajustar não está mais lá; revise o ajuste.');
    }
    source = source.replace(from, () => to);
  }
  writeFileSync(file, source);
  return 'patched';
}

if (require.main === module) console.log('patch-scroll-view: ' + patchScrollView(path.resolve(__dirname, '..')));
