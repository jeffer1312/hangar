import { createRequire } from 'node:module';
import { vi } from 'vitest';

/** Os construtores de gesto de verdade, sem a parte nativa. A biblioteca fica na raiz ou em `mobile/`, conforme a instalação. */
export const realGestures = async () => (await vi.importActual<{ GestureObjects: typeof import('react-native-gesture-handler').Gesture }>(
  createRequire(import.meta.url).resolve('react-native-gesture-handler/lib/module/handlers/gestures/gestureObjects.js'),
)).GestureObjects;
