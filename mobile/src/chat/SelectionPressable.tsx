import { useRef } from 'react';
import { Pressable, type PressableProps } from 'react-native';
import { useSelectableToggle } from './tools/useSelectableToggle';

type Props = Omit<PressableProps, 'onPress'> & { onPress: () => void };
type PositionEvent = { nativeEvent: { pageX: number; pageY: number } };

/** Mantém a seleção nativa do texto sem transformar sua soltura em resposta. */
export function SelectionPressable({ onPress, ...props }: Props) {
  const gesture = useSelectableToggle(onPress);
  const origin = useRef<{ x: number; y: number } | null>(null);
  const dragged = useRef(false);
  function begin(event: PositionEvent) {
    origin.current = { x: event.nativeEvent.pageX, y: event.nativeEvent.pageY };
    dragged.current = false;
  }
  function move(event: PositionEvent) {
    if (origin.current && Math.hypot(event.nativeEvent.pageX - origin.current.x, event.nativeEvent.pageY - origin.current.y) > 6) {
      dragged.current = true;
    }
  }
  return <Pressable {...props} {...gesture}
    onTouchStart={begin}
    onTouchMove={move}
    onTouchCancel={() => { dragged.current = true; }}
    onPointerDown={begin}
    onPointerMove={(event) => { if (event.nativeEvent.buttons === 1) move(event); }}
    onPointerCancel={() => { dragged.current = true; }}
    onPress={() => { if (!dragged.current) gesture.onPress(); }}
  />;
}
