import * as React from 'react';

function domProps(props: any) {
  const { style, accessibilityRole, accessibilityLabel, accessibilityHint, accessibilityState, numberOfLines, onPress, ...rest } = props;
  const { onAccessibilityAction } = rest;
  // O `Pressable` aceita estilo em função do estado: o teste vê o de repouso.
  const raw = typeof style === 'function' ? style({ pressed: false }) : style;
  const normalizedStyle = Array.isArray(raw) ? Object.assign({}, ...raw.flat(Infinity).filter(Boolean)) : raw;
  return {
    ...rest,
    ...(normalizedStyle ? { style: normalizedStyle } : {}),
    ...(accessibilityRole ? { role: accessibilityRole } : {}),
    ...(accessibilityLabel ? { 'aria-label': accessibilityLabel } : {}),
    ...(accessibilityHint ? { 'aria-description': accessibilityHint } : {}),
    // Como o leitor de tela recebe o `accessibilityState` no aparelho.
    ...(accessibilityState?.disabled !== undefined ? { 'aria-disabled': String(accessibilityState.disabled) } : {}),
    ...(accessibilityState?.checked !== undefined ? { 'aria-checked': String(accessibilityState.checked) } : {}),
    ...(accessibilityState?.busy !== undefined ? { 'aria-busy': String(accessibilityState.busy) } : {}),
    ...(accessibilityState?.expanded !== undefined ? { 'aria-expanded': String(accessibilityState.expanded) } : {}),
    // O valor falado do controle: é onde fica o que o desenho mostra só como ícone.
    ...(props.accessibilityValue?.text ? { 'aria-valuetext': props.accessibilityValue.text } : {}),
    ...(onPress ? { onClick: onPress } : {}),
    // O controle ajustável (`adjustable`) recebe do leitor de tela um passo por vez: no teste, as setas.
    ...(onAccessibilityAction ? { onKeyDown: (e: any) => {
      const actionName = e.key === 'ArrowRight' ? 'increment' : e.key === 'ArrowLeft' ? 'decrement' : null;
      if (actionName) onAccessibilityAction({ nativeEvent: { actionName } });
    } } : {}),
  };
}

export const View = (props: any) => React.createElement('div', domProps(props), props.children);
export const Text = (props: any) => React.createElement('span', domProps(props), props.children);
export const Pressable = (props: any) => React.createElement('button', { ...domProps(props), disabled: props.disabled }, props.children);
export const Switch = (props: any) => React.createElement('button', { role: 'switch', 'aria-label': props.accessibilityLabel, 'aria-checked': props.value, disabled: props.disabled,
  onClick: () => props.onValueChange?.(!props.value) });
export const ScrollView = (props: any) => React.createElement('div', domProps(props), props.children);
export const FlatList = (props: any) => React.createElement('div', null,
  (props.data ?? []).map((item: any, index: number) => React.createElement(React.Fragment,
    { key: props.keyExtractor ? props.keyExtractor(item, index) : index }, props.renderItem({ item, index }))),
  props.ListEmptyComponent && !(props.data ?? []).length
    ? (typeof props.ListEmptyComponent === 'function' ? React.createElement(props.ListEmptyComponent) : props.ListEmptyComponent) : null);
export const ActivityIndicator =() => React.createElement('div', null, 'loading');
// Animação parada: o teste olha o conteúdo, não o movimento.
const animacao = () => ({ start: () => {}, stop: () => {} });
class AnimatedValue {
  constructor(public value: number) {}
  setValue(value: number) { this.value = value; }
  stopAnimation(done?: (value: number) => void) { done?.(this.value); }
  interpolate({ inputRange, outputRange }: { inputRange: number[]; outputRange: (number | string)[] }) {
    const at = inputRange.findIndex((x) => x >= this.value);
    return outputRange[at < 0 ? outputRange.length - 1 : at];
  }
}
const animatedNumber = (x: AnimatedValue | number) => (x instanceof AnimatedValue ? x.value : x);
export const Animated = {
  Value: AnimatedValue,
  View, Text,
  multiply: (a: AnimatedValue | number, b: AnimatedValue | number) => new AnimatedValue(animatedNumber(a) * animatedNumber(b)),
  timing: animacao, sequence: animacao, loop: animacao,
};
type Curve = (t: number) => number;
export const Easing = {
  linear: ((t) => t) as Curve, quad: ((t) => t * t) as Curve, sin: ((t) => 1 - Math.cos((t * Math.PI) / 2)) as Curve,
  inOut: (easing: Curve): Curve => (t) => (t < 0.5 ? easing(t * 2) / 2 : 1 - easing((1 - t) * 2) / 2),
};
export const Linking = { openURL: (_url: string) => Promise.resolve() };
export const InteractionManager = { runAfterInteractions: (task: () => void) => { const t = setTimeout(task, 0); return { cancel: () => clearTimeout(t) }; } };
export const Platform = { OS: 'android', select: (x: any) => x.android ?? x.default };
export const PixelRatio = { get: () => 3 };
export const BackHandler = { addEventListener: () => ({ remove() {} }), exitApp() {} };
export const TextInput = (props: any) => React.createElement('textarea', {
  ...domProps(props),
  onInput: (event: React.FormEvent<HTMLTextAreaElement>) => props.onChangeText?.(event.currentTarget.value),
});
export const TurboModuleRegistry = { get: () => null };
export const StyleSheet = { create: (x: any) => x, flatten: (x: any) => x };
export const Modal = (props: any) => (props.visible === false ? null : React.createElement('div', null, props.children));
export const Alert = { alert: (..._args: unknown[]) => {} };
export const AppState = { currentState: 'active', addEventListener: () => ({ remove: () => {} }) };
export const Keyboard ={ dismiss: () => {}, isVisible: () => false, addListener: () => ({ remove: () => {} }) };
export const useWindowDimensions = () => ({ width: 390, height: 844, scale: 3, fontScale: 1 });
export const Dimensions = {
  get: (_dimension: 'window' | 'screen') => ({ width: 390, height: 844, scale: 3, fontScale: 1 }),
  addEventListener: () => ({ remove: () => {} }),
};
export const Appearance = { setColorScheme: (_s: 'light' | 'dark' | 'unspecified') => {} };
export const AccessibilityInfo = {
  isScreenReaderEnabled: () => Promise.resolve(false),
  isReduceTransparencyEnabled: () => Promise.resolve(false),
  addEventListener: () => ({ remove: () => {} }),
  announceForAccessibility: () => {},
};
