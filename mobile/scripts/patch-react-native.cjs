const { existsSync, readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

// Traz para o React Native 0.86 a correção do commit 79ea4a1a194b (PR #60306, com o #59628 em que ele se
// apoia): uma View que deixa de cortar o conteúdo, ou que é reaproveitada, devolvia os filhos fora de
// ordem, e a checagem do unmount lia subviews[index] além do fim ao montar a mensagem, o que derruba o app
// em produção com NSRangeException. Só vale com o React Native compilado do código-fonte
// (ios.buildReactNativeFromSource no app.json); o binário pré-compilado ignora este arquivo.
const MARK = '// hangar: patch-react-native';
const FILE = 'React/Fabric/Mounting/ComponentViews/View/RCTViewComponentView.mm';

const EDITS = [
  [
    '  [self clearExistingBackgroundImageLayers];\n\n  _propKeysManagedByAnimated_DO_NOT_USE_THIS_IS_BROKEN = nil;\n',
    '  [self clearExistingBackgroundImageLayers];\n\n' +
      '  ' + MARK + '\n' +
      '  // Drop the clipping container of the previous owner. Fabric mounts a view\'s\n' +
      '  // children before it applies that view\'s props, so a container left in place\n' +
      '  // would receive the next owner\'s children.\n' +
      '  _useCustomContainerView = NO;\n' +
      '  [self currentContainerView];\n\n' +
      '  _propKeysManagedByAnimated_DO_NOT_USE_THIS_IS_BROKEN = nil;\n',
  ],
  [
    '      for (UIView *subview in _containerView.subviews) {\n        [effectiveContentView addSubview:subview];\n      }\n',
    '      // Put the children back below the layers this view draws itself (box\n' +
      '      // shadows, outlines). insertSubview:atIndex: counts sublayers, so appending\n' +
      '      // them after those layers would shift every later mount by one.\n' +
      '      NSArray<UIView *> *subviews = _containerView.subviews;\n' +
      '      for (NSUInteger index = 0; index < subviews.count; index++) {\n' +
      '        [effectiveContentView insertSubview:subviews[index] atIndex:index];\n' +
      '      }\n',
  ],
  [
    '  } else {\n    RCTAssert(\n        childComponentView.superview != nil,\n',
    '  } else {\n' +
      '    // This getter can migrate children from a recycled clipping container.\n' +
      '    // Reconcile before reading superview, even when assertions are disabled.\n' +
      '    [[maybe_unused]] UIView *containerView = self.currentContainerView;\n' +
      '    RCTAssert(\n        childComponentView.superview != nil,\n',
  ],
  [
    '        childComponentView.superview == self.currentContainerView,\n',
    '        childComponentView.superview == containerView,\n',
  ],
  [
    '    RCTAssert(\n' +
      '        (self.currentContainerView.subviews.count > index) &&\n' +
      '            [self.currentContainerView.subviews objectAtIndex:index] == childComponentView,\n' +
      '        @"Attempt to unmount a view which has a different index. (parent: %@, child: %@, index: %@, actual index: %@, tag at index: %@)",\n' +
      '        self,\n        childComponentView,\n        @(index),\n' +
      '        @([self.currentContainerView.subviews indexOfObject:childComponentView]),\n' +
      '        @([[self.currentContainerView.subviews objectAtIndex:index] tag]));\n',
    '#ifndef NS_BLOCK_ASSERTIONS\n' +
      '    NSArray<UIView *> *containerSubviews = containerView.subviews;\n' +
      '    BOOL isIndexInBounds = index >= 0 && (NSUInteger)index < containerSubviews.count;\n' +
      '    RCTAssert(\n' +
      '        isIndexInBounds && [containerSubviews objectAtIndex:index] == childComponentView,\n' +
      '        @"Attempt to unmount a view which has a different index. (parent: %@, child: %@, index: %@, actual index: %@, tag at index: %@)",\n' +
      '        self,\n        childComponentView,\n        @(index),\n' +
      '        @([containerSubviews indexOfObject:childComponentView]),\n' +
      '        isIndexInBounds ? @([[containerSubviews objectAtIndex:index] tag]) : @"out of bounds");\n' +
      '#endif\n',
  ],
];

function patchReactNative(mobileDir) {
  const plugins = require(path.join(mobileDir, 'app.json')).expo.plugins;
  const props = plugins.find((p) => Array.isArray(p) && p[0] === 'expo-build-properties');
  // Sem compilar do código-fonte o binário sai sem a correção, e o crash voltaria calado.
  if (props?.[1]?.ios?.buildReactNativeFromSource !== true) {
    throw new Error('patch-react-native: o app.json perdeu ios.buildReactNativeFromSource; sem ele o ajuste não chega ao binário.');
  }
  let pkg;
  try { pkg = require.resolve('react-native/package.json', { paths: [mobileDir] }); } catch { return 'absent'; }
  const file = path.join(path.dirname(pkg), FILE);
  if (!existsSync(file)) throw new Error('patch-react-native: ' + file + ' não existe mais; revise o ajuste.');
  let source = readFileSync(file, 'utf8');
  if (source.includes(MARK)) return 'already';
  for (const [from, to] of EDITS) {
    // Trecho ausente ou repetido: a versão do React Native mudou, e seguir geraria o binário sem a correção.
    if (source.split(from).length !== 2) {
      throw new Error('patch-react-native: ' + file + ' mudou e o trecho a corrigir não está mais lá; revise o ajuste.');
    }
    source = source.replace(from, () => to);
  }
  writeFileSync(file, source);
  return 'patched';
}

if (require.main === module) console.log('patch-react-native: ' + patchReactNative(path.resolve(__dirname, '..')));

module.exports = { patchReactNative };
