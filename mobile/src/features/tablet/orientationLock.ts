import { Dimensions, type ModalProps } from 'react-native';
import * as ScreenOrientation from 'expo-screen-orientation';
import { registrarDiag } from '@hangar/core';
import { TABLET_MIN_SIDE } from './layout';

export function orientationFor({ width, height }: { width: number; height: number }): 'portrait' | 'free' {
  return Math.min(width, height) < TABLET_MIN_SIDE ? 'portrait' : 'free';
}

// Sem isto o iOS só aceita retrato no Modal, e um vídeo deitado por cima derrubaria o app. Quem decide a posição da tela
// é a trava daqui.
export const ANY_ORIENTATION: ModalProps['supportedOrientations'] = ['portrait', 'portrait-upside-down', 'landscape', 'landscape-left', 'landscape-right'];

// Vídeo deitado na tela cheia: enquanto estiver, a trava do app não volta ao retrato. Virar a tela muda as dimensões, e o
// layout reaplica a trava a cada mudança.
let landscape = false;

/** Deita a tela do celular até `unlockLandscape`, mesmo com a rotação do sistema travada. No tablet a tela já gira
 *  sozinha e nada muda. */
export async function lockLandscape(): Promise<void> {
  if (landscape || orientationFor(Dimensions.get('screen')) !== 'portrait') return;
  landscape = true;
  try {
    await ScreenOrientation.lockAsync(ScreenOrientation.OrientationLock.LANDSCAPE);
  } catch (e) {
    landscape = false;
    throw e;
  }
}

export async function unlockLandscape(): Promise<void> {
  if (!landscape) return;
  landscape = false;
  await applyOrientationLock();
}

export function reportLockFailure(e: unknown) {
  registrarDiag({ evento: 'orientation.lock_failed', nivel: 'erro', codigo: 'orientation_lock_failed', detalhe: e instanceof Error ? e.message : String(e) });
}

export async function applyOrientationLock(screen = Dimensions.get('screen')): Promise<void> {
  if (landscape) return;
  if (orientationFor(screen) === 'portrait') {
    await ScreenOrientation.lockAsync(ScreenOrientation.OrientationLock.PORTRAIT_UP);
  } else {
    await ScreenOrientation.unlockAsync();
  }
}
