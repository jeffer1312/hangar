const { existsSync, readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

// A pilha nativa do iOS adia a troca de tela enquanto o UIKit diz que há uma transição, e só volta a tentar
// quando ela avisa que acabou. Se o aviso não vem (sair do app logo depois de voltar), toda tela aberta dali
// em diante fica escondida até o app ser fechado (react-native-screens#4503). O ajuste confere a transição
// de tempos em tempos e, parada além do prazo, troca as telas sem animação.
const MARK = '// hangar: patch-react-native-screens';
const FILE = 'ios/RNSScreenStack.mm';

const EDITS = [
  [
    '  BOOL _updateScheduled;\n',
    `  BOOL _updateScheduled;
  ${MARK}
  NSUInteger _deferredUpdateGeneration;
  __weak id<UIViewControllerTransitionCoordinator> _stalledTransition;
`,
  ],
  [
    '- (void)setPushViewControllers:(NSArray<UIViewController *> *)controllers\n{\n',
    `- (BOOL)isUserDraggingBack
{
  if (_controller.interactivePopGestureRecognizer.numberOfTouches > 0) {
    return YES;
  }
#if RNS_IPHONE_OS_VERSION_AVAILABLE(26_0)
  if (@available(iOS 26, *)) {
    return _controller.interactiveContentPopGestureRecognizer.numberOfTouches > 0;
  }
#endif
  return NO;
}

- (void)watchDeferredUpdate:(NSUInteger)generation
              forTransition:(id<UIViewControllerTransitionCoordinator>)transition
                    elapsed:(NSTimeInterval)elapsed
{
  static const NSTimeInterval interval = 0.1;
  static const NSTimeInterval limit = 2.0;
  __weak RNSScreenStackView *weakSelf = self;
  __weak id<UIViewControllerTransitionCoordinator> weakTransition = transition;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(interval * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    RNSScreenStackView *strongSelf = weakSelf;
    if (strongSelf == nil || !strongSelf->_updateScheduled || strongSelf->_deferredUpdateGeneration != generation) {
      return;
    }
    id<UIViewControllerTransitionCoordinator> current = strongSelf->_controller.transitionCoordinator;
    if (current != nil && current == weakTransition) {
      // Time only counts while the transition should be moving by itself. A touch holds the clock instead of
      // resetting it: the iOS 26 recognizer follows any touch, and taps on a stuck screen would postpone the fix.
      const BOOL isActive = UIApplication.sharedApplication.applicationState == UIApplicationStateActive;
      const NSTimeInterval next = !isActive ? 0 : [strongSelf isUserDraggingBack] ? elapsed : elapsed + interval;
      if (next < limit) {
        [strongSelf watchDeferredUpdate:generation forTransition:current elapsed:next];
        return;
      }
      strongSelf->_stalledTransition = current;
    }
    strongSelf->_updateScheduled = NO;
    [strongSelf updateContainer];
  });
}

- (void)setPushViewControllers:(NSArray<UIViewController *> *)controllers
{
`,
  ],
  [
    '  if (_controller.transitionCoordinator != nil) {\n    if (!_updateScheduled) {\n      _updateScheduled = YES;\n',
    `  id<UIViewControllerTransitionCoordinator> transition = _controller.transitionCoordinator;
  const BOOL isStalled = transition != nil && transition == _stalledTransition;
  if (transition != nil && !isStalled) {
    if (!_updateScheduled) {
      _updateScheduled = YES;
      [self watchDeferredUpdate:++_deferredUpdateGeneration forTransition:transition elapsed:0];
`,
  ],
  [
    '  if (firstTimePush) {\n    // nothing pushed yet\n',
    '  if (firstTimePush || isStalled) {\n    // nothing pushed yet, or a stalled transition that would swallow another animation\n',
  ],
];

function patchScreens(mobileDir) {
  const plugins = require(path.join(mobileDir, 'app.json')).expo.plugins;
  const props = plugins.find((p) => Array.isArray(p) && p[0] === 'expo-build-properties');
  // Sem compilar do código-fonte, o Expo usa a biblioteca pronta e o binário sai sem a correção.
  if (props?.[1]?.ios?.buildReactNativeFromSource !== true) {
    throw new Error('patch-react-native-screens: o app.json perdeu ios.buildReactNativeFromSource; sem ele o ajuste não chega ao binário.');
  }
  let pkg;
  try { pkg = require.resolve('react-native-screens/package.json', { paths: [mobileDir] }); } catch { return 'absent'; }
  const file = path.join(path.dirname(pkg), FILE);
  if (!existsSync(file)) throw new Error('patch-react-native-screens: ' + file + ' não existe mais; revise o ajuste.');
  let source = readFileSync(file, 'utf8');
  if (source.includes(MARK)) return 'already';
  for (const [from, to] of EDITS) {
    // Trecho ausente ou repetido: a versão mudou, e seguir geraria o binário sem a correção.
    if (source.split(from).length !== 2) {
      throw new Error('patch-react-native-screens: ' + file + ' mudou e o trecho a corrigir não está mais lá; revise o ajuste.');
    }
    source = source.replace(from, () => to);
  }
  writeFileSync(file, source);
  return 'patched';
}

if (require.main === module) console.log('patch-react-native-screens: ' + patchScreens(path.resolve(__dirname, '..')));
