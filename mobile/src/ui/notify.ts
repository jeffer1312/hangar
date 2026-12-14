import { createAudioPlayer, type AudioPlayer } from 'expo-audio';
import { useVoiceAudioState } from '../features/voice/audioSession';
import { toast } from './Toast';
import { haptic } from './haptics';

// Convite e pedido de acesso chegam com a pessoa olhando outra tela: som e vibração chamam a atenção.
const CHIME = require('../../assets/sounds/invite.wav') as number;
let player: AudioPlayer | null = null;

function playChime(): void {
  // Na chamada de voz o som entraria no microfone e cortaria a fala.
  if (useVoiceAudioState.getState().voiceActive) return;
  try {
    // Sem isto, o fim do som no iOS desliga o áudio do app e corta um ditado em andamento.
    player ??= createAudioPlayer(CHIME, { keepAudioSessionActive: true });
    const p = player;
    void p.seekTo(0).then(() => p.play(), (e: unknown) => console.warn('notify_chime_failed', e));
  } catch (e) {
    console.warn('notify_chime_failed', e);
  }
}

/** Aviso que pede ação: toast com botão, vibração e o som curto do convite. */
export function notify(title: string, body: string, action?: { label: string; onPress: () => void }) {
  haptic.success();
  playChime();
  return toast.notice(title, body, action);
}
