import { useRef } from 'react';
import { View, type GestureResponderEvent, type ViewProps } from 'react-native';

type Props = ViewProps & { disabled?: boolean; onPress: () => void };

// O Pressable pai intercepta o movimento que o Text nativo usa para selecionar no Android.
export function SelectionPressable({ onPress, disabled, ...props }: Props) {
  const touch = useRef<{ x: number; y: number; start: number } | null>(null);
  function cancel() { touch.current = null; }
  function move({ nativeEvent: e }: GestureResponderEvent) {
    const p = touch.current;
    if (p && Math.hypot(e.pageX - p.x, e.pageY - p.y) > 6) cancel();
  }
  function end(event: GestureResponderEvent) {
    move(event);
    const p = touch.current;
    cancel();
    if (!disabled && p && event.nativeEvent.timestamp - p.start < 500) onPress();
  }
  return <View {...props} accessible focusable={!disabled}
    accessibilityActions={[{ name: 'activate' }]}
    onAccessibilityAction={({ nativeEvent }) => { if (!disabled && nativeEvent.actionName === 'activate') onPress(); }}
    onTouchStart={({ nativeEvent: e }) => { touch.current = e.touches.length === 1 ? { x: e.pageX, y: e.pageY, start: e.timestamp } : null; }}
    onTouchMove={move} onTouchCancel={cancel} onTouchEnd={end}
  />;
}
