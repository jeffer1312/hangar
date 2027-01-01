import { useCallback, useState, type RefObject } from 'react';
import { Gesture } from 'react-native-gesture-handler';
import { useSharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import type { WebView } from 'react-native-webview';
import type { CompareStage } from '@hangar/core';

// Metade da faixa em volta da linha que pega no primeiro toque.
const GRIP = 32;
const SIDEWAYS = 6;

/** Arrasta a cortina do antes e depois dentro da conversa. Quem reconhece o dedo é o app, na hora: a página só o avisaria
 *  depois de a rolagem da conversa já ter tomado o toque. Na faixa da linha pega em qualquer direção; no resto da imagem,
 *  só o dedo que anda de lado, e o que desce rola a conversa. */
export function useCurtainGesture(web: RefObject<WebView | null>) {
  const [any, setAny] = useState(false);
  const stages = useSharedValue<CompareStage[]>([]);
  // A cortina sob o dedo (-1 = nenhuma), a distância dele até a linha, onde o toque começou e se já arrasta.
  const held = useSharedValue({ index: -1, off: 0, x: 0, y: 0, on: false });
  const onStages = useCallback((next: CompareStage[]) => { stages.value = next; setAny(next.length > 0); }, [stages]);
  const move = useCallback((index: number, at: number) => {
    web.current?.injectJavaScript(`window.__hangarCurtain&&window.__hangarCurtain(${index},${at.toFixed(2)});true`);
  }, [web]);

  const gesture = Gesture.Pan().enabled(any).manualActivation(true).maxPointers(1)
    .onTouchesDown((e, manager) => {
      const touch = e.allTouches[0];
      if (!touch || e.numberOfTouches > 1) { manager.fail(); return; }
      const index = stages.value.findIndex(([left, top, w, h]) => touch.x >= left && touch.x <= left + w && touch.y >= top && touch.y <= top + h);
      if (index < 0) { manager.fail(); return; }
      const [left, , w, , at] = stages.value[index];
      const off = touch.x - (left + (w * at) / 100);
      const near = Math.abs(off) <= GRIP;
      held.value = { index, off: near ? off : 0, x: touch.x, y: touch.y, on: near };
      if (near) manager.activate();
    })
    .onTouchesMove((e, manager) => {
      const touch = e.allTouches[0];
      if (!touch || held.value.on) return;
      const x = Math.abs(touch.x - held.value.x);
      const y = Math.abs(touch.y - held.value.y);
      if (x > SIDEWAYS && x > y) {
        held.value = { ...held.value, on: true };
        manager.activate();
      } else if (y > SIDEWAYS) manager.fail();
    })
    .onUpdate((e) => {
      const { index, off } = held.value;
      const stage = stages.value[index];
      if (!stage) return;
      const at = Math.min(100, Math.max(0, ((e.x - off - stage[0]) / stage[2]) * 100));
      stages.value = stages.value.map((s, i) => (i === index ? [s[0], s[1], s[2], s[3], at] : s));
      scheduleOnRN(move, index, at);
    });
  return { gesture, onStages };
}
