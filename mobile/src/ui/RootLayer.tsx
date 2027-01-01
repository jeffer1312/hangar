import { useEffect, useId, useLayoutEffect, useRef, type ReactNode } from 'react';
import { BackHandler, Keyboard, Modal, Platform } from 'react-native';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
import Animated, { FadeIn } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { create } from 'zustand';
import { ANY_ORIENTATION } from '../features/tablet/orientationLock';

const useLayers = create<{ layers: ReadonlyMap<string, ReactNode> }>(() => ({ layers: new Map() }));

/** Alguma camada aberta: o leitor de tela não entra no que ela cobre. */
export const useRootLayerOpen = () => useLayers((s) => s.layers.size > 0);

interface RootLayerProps {
  children: ReactNode;
  onClose: () => void;
  /** Só o iOS, onde a camada é um Modal. */
  transparent?: boolean;
}

/** Camada sobre o app inteiro. No Android ela mora na janela do app, desenhada pelo `RootLayerHost`: o Modal abre outra
 *  janela, que mantém as barras do sistema que o app escondeu e recebe as margens da janela de baixo. */
export function RootLayer(props: RootLayerProps) {
  return Platform.OS === 'android' ? <WindowLayer {...props} /> : <ModalLayer {...props} />;
}

function ModalLayer({ children, onClose, transparent = false }: RootLayerProps) {
  return (
    <Modal visible transparent={transparent} animationType="fade" supportedOrientations={ANY_ORIENTATION} onRequestClose={onClose}>
      <GestureHandlerRootView style={styles.fill}>{children}</GestureHandlerRootView>
    </Modal>
  );
}

function WindowLayer({ children, onClose }: RootLayerProps) {
  const id = useId();
  const close = useRef(onClose);
  useLayoutEffect(() => {
    close.current = onClose;
    useLayers.setState(({ layers }) => ({ layers: new Map(layers).set(id, children) }));
  }, [id, children, onClose]);
  useEffect(() => {
    // O Modal tirava o foco da caixa sozinho.
    Keyboard.dismiss();
    const back = BackHandler.addEventListener('hardwareBackPress', () => { close.current(); return true; });
    return () => {
      back.remove();
      useLayers.setState(({ layers }) => {
        const rest = new Map(layers);
        rest.delete(id);
        return { layers: rest };
      });
    };
  }, [id]);
  return null;
}

/** Uma vez, na raiz do app, depois das telas. */
export function RootLayerHost() {
  const layers = useLayers((s) => s.layers);
  return [...layers].map(([id, node], i) => (
    // O leitor de tela só entra na camada de cima.
    <Animated.View key={id} entering={FadeIn.duration(150)} style={styles.layer}
      importantForAccessibility={i < layers.size - 1 ? 'no-hide-descendants' : 'auto'}>{node}</Animated.View>
  ));
}

const styles = StyleSheet.create(() => ({
  fill: { flex: 1 },
  layer: { ...StyleSheet.absoluteFillObject },
}));
