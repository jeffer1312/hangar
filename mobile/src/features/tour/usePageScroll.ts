import { useCallback, useEffect, useRef } from 'react';
import type { NativeScrollEvent, NativeSyntheticEvent } from 'react-native';
import { anchorsScrolled, registerScroller } from './anchors';

/**
 * Liga a rolagem da página ao tour: ele traz a peça à vista antes do balão e mede de novo quando a página anda.
 * `start` é a posição do topo antes do primeiro evento (no iOS, o recuo automático faz dela `-header`).
 */
export function usePageScroll({ focused, header, start = 0, scrollTo }: {
  focused: boolean; header: number; start?: number; scrollTo: (y: number, animated: boolean) => void;
}) {
  const offset = useRef<number | null>(null);
  const live = useRef({ header, start, scrollTo });
  live.current = { header, start, scrollTo };
  useEffect(() => {
    if (!focused) return;
    return registerScroller({
      top: () => live.current.header,
      by: (dy, animated) => live.current.scrollTo((offset.current ?? live.current.start) + dy, animated),
    });
  }, [focused]);
  const onScroll = useCallback((event: NativeSyntheticEvent<NativeScrollEvent>) => {
    offset.current = event.nativeEvent.contentOffset.y;
    anchorsScrolled();
  }, []);
  const onContentSizeChange = useCallback(() => anchorsScrolled(), []);
  return { onScroll, onContentSizeChange };
}
