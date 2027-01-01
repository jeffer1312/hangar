import { useLayoutEffect, useMemo, useState } from 'react';
import { Gesture } from 'react-native-gesture-handler';
import { useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';

/** Quanto a mídia ampliada pode andar para cada lado sem mostrar a borda: metade do que ela, no
 *  tamanho em que aparece (`contain`), passa da caixa. Caixa ainda sem medida não limita. */
export function panLimits(boxW: number, boxH: number, natW: number, natH: number, scale: number): { x: number; y: number } {
  'worklet';
  if (!(boxW > 0 && boxH > 0)) return { x: Infinity, y: Infinity };
  const fit = natW > 0 && natH > 0 ? Math.min(boxW / natW, boxH / natH) : 0;
  const w = fit ? natW * fit : boxW;
  const h = fit ? natH * fit : boxH;
  return { x: Math.max(0, (w * scale - boxW) / 2), y: Math.max(0, (h * scale - boxH) / 2) };
}

export function clampPan(v: number, limit: number): number {
  'worklet';
  return Math.min(limit, Math.max(-limit, v));
}

const ZOOM_MAX = 6;

/** Zoom do vídeo: a pinça amplia no ponto entre os dedos e anda com eles; ampliado, um dedo arrasta. O arrasto só existe
 *  com zoom, para não disputar os gestos da tela. `aspect`: largura sobre altura do vídeo, nula enquanto não se sabe. */
export function useVideoZoom(aspect: number | null, onPinch: () => void) {
  const [zoomed, setZoomed] = useState(false);
  const scale = useSharedValue(1);
  const x = useSharedValue(0);
  const y = useSharedValue(0);
  const from = useSharedValue({ scale: 1, x: 0, y: 0, px: 0, py: 0 });
  const box = useSharedValue({ w: 0, h: 0 });
  const nat = useSharedValue(aspect ?? 0);
  useLayoutEffect(() => { nat.value = aspect ?? 0; }, [nat, aspect]);

  const pinch = Gesture.Pinch()
    .onStart((e) => {
      // O ponto do vídeo que está entre os dedos, em medida sem zoom.
      const px = (e.focalX - box.value.w / 2 - x.value) / scale.value;
      const py = (e.focalY - box.value.h / 2 - y.value) / scale.value;
      from.value = { scale: scale.value, x: x.value, y: y.value, px, py };
      scheduleOnRN(onPinch);
    })
    .onUpdate((e) => {
      // Ao soltar um dedo, o centro pula para o outro.
      if (e.numberOfPointers < 2) return;
      const next = Math.min(ZOOM_MAX, Math.max(1, from.value.scale * e.scale));
      const lim = panLimits(box.value.w, box.value.h, nat.value, nat.value ? 1 : 0, next);
      scale.value = next;
      x.value = clampPan(e.focalX - box.value.w / 2 - from.value.px * next, lim.x);
      y.value = clampPan(e.focalY - box.value.h / 2 - from.value.py * next, lim.y);
    })
    .onEnd(() => {
      const on = scale.value > 1.05;
      if (!on) {
        scale.value = withTiming(1);
        x.value = withTiming(0);
        y.value = withTiming(0);
      }
      scheduleOnRN(setZoomed, on);
    });
  const pan = Gesture.Pan().enabled(zoomed).maxPointers(1)
    .onStart(() => { from.value = { ...from.value, x: x.value, y: y.value }; })
    .onUpdate((e) => {
      const lim = panLimits(box.value.w, box.value.h, nat.value, nat.value ? 1 : 0, scale.value);
      x.value = clampPan(from.value.x + e.translationX, lim.x);
      y.value = clampPan(from.value.y + e.translationY, lim.y);
    });

  const style = useAnimatedStyle(() => ({ transform: [{ translateX: x.value }, { translateY: y.value }, { scale: scale.value }] }));
  const layout = useMemo(() => (w: number, h: number) => {
    const before = box.value;
    box.value = { w, h };
    // Virar a tela muda a caixa: o deslocamento antigo mostraria a borda.
    if (before.w && (before.w !== w || before.h !== h)) { scale.value = 1; x.value = 0; y.value = 0; setZoomed(false); }
  }, [box, scale, x, y]);
  return { gesture: Gesture.Simultaneous(pinch, pan), style, layout };
}
