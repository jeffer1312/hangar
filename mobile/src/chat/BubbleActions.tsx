import { useEffect, useRef, useState } from 'react';
import { Pressable, Share, Text, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { createAudioPlayer, type AudioPlayer } from 'expo-audio';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { sintetizarTts, ttsAudioUrl } from '@hangar/core';
import { Icon } from '../ui/Icon';
import { toast } from '../ui/Toast';
import { useServers } from '../stores/servers';
import { useVoiceAudioState } from '../features/voice/audioSession';
import * as m from '@hangar/core/src/paraglide/messages';

function hora(ts?: number | null) {
  return ts ? new Date(ts * 1000).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' }) : '';
}

// UM tocador por vez, no módulo: o AudioPlayer é objeto nativo que só some com `remove()`, e o
// "Ouvir" de outra bolha tem que interromper o anterior em vez de sobrepor as duas vozes.
let tocando: AudioPlayer | null = null;
let audioGeneration = 0;
function pararTocando() {
  tocando?.remove();
  tocando = null;
}

/** Sair da conversa cala a voz: o tocador é do módulo, e sem isto ele seguiria tocando sem dono. */
export function pararTts() {
  pararTocando();
}

// O tocador sobrevive à bolha virtualizada; a chamada também invalida sínteses ainda em voo.
useVoiceAudioState.subscribe((state, previous) => {
  if (state.voiceActive && !previous.voiceActive) {
    audioGeneration++;
    pararTts();
  }
});

// O `addListener` vem do EventEmitter que o AudioPlayer herda, mas o expo-modules-core está
// aninhado em expo/node_modules e o TS não resolve a classe base daqui — só a assinatura que
// usamos, então, em vez do tipo inteiro.
type ComListener = {
  addListener(evento: 'playbackStatusUpdate', fn: (s: { didJustFinish: boolean; error: string | null }) => void): unknown;
};

// Hora + copiar/compartilhar/ouvir, discretos: fechado é só "14:02 ⋯" apagado, e o ⋯ abre os três
// ícones no lugar. Ícone grande em toda resposta disputava atenção com o texto. `defaultOpen` é de
// quem já abriu por gesto (toque longo na bolha do usuário). Compartilhar usa o Share do RN; Ouvir
// chama o mesmo POST /api/tts da PWA e toca a URL devolvida.
export function BubbleActions({ text, ts, serverId, ouvir = true, defaultOpen = false, align = 'start' }: {
  text: string;
  ts?: number | null;
  serverId?: string;
  ouvir?: boolean;
  defaultOpen?: boolean;
  align?: 'start' | 'end';
}) {
  const { theme } = useUnistyles();
  const c = theme.tokens.text.muted;
  const [aberto, setAberto] = useState(defaultOpen);
  const voiceActive = useVoiceAudioState((state) => state.voiceActive);
  // A lista é virtualizada: a bolha pode sair da tela antes de o /api/tts responder.
  const vivo = useRef(true);
  useEffect(() => () => { vivo.current = false; }, []);

  const copiar = async () => {
    try {
      await Clipboard.setStringAsync(text);
      toast.ok(m.toast_copiado());
    } catch (e) {
      toast.erro(e instanceof Error ? e.message : String(e));
    }
  };
  // Cancelar resolve com `dismissedAction`; rejeição aqui é falha de verdade.
  const compartilhar = async () => {
    try {
      await Share.share({ message: text });
    } catch (e) {
      toast.erro(e instanceof Error ? e.message : String(e));
    }
  };
  const falar = async () => {
    if (useVoiceAudioState.getState().voiceActive) return;
    const generation = audioGeneration;
    const server = useServers.getState().servers.find((s) => s.id === serverId);
    if (!server) { toast.erro(m.chat_servidor_removido()); return; }
    try {
      const r = await sintetizarTts({ text }, server);
      if (!vivo.current || generation !== audioGeneration || useVoiceAudioState.getState().voiceActive) return;
      pararTocando();
      // Sem isto, o fim da leitura no iOS desliga o áudio do app e corta um ditado em andamento.
      const p = createAudioPlayer(ttsAudioUrl(r.url, server), { keepAudioSessionActive: true });
      tocando = p;
      // A URL pode responder 404, ou o áudio não decodificar: sem olhar o `error` do status, a
      // pessoa toca "Ouvir" e não acontece som nenhum, sem aviso.
      (p as unknown as ComListener).addListener('playbackStatusUpdate', (s) => {
        if (tocando !== p) return;
        if (s.error) {
          pararTocando();
          toast.erro(s.error);
        } else if (s.didJustFinish) pararTocando();
      });
      p.play();
    } catch (e) {
      toast.erro(e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <View style={[styles.row, align === 'end' && styles.fim]}>
      {ts ? <Text style={[styles.hora, { color: c }]}>{hora(ts)}</Text> : null}
      {!aberto ? (
        <Pressable onPress={() => setAberto(true)} style={styles.btn} accessibilityRole="button"
          accessibilityLabel={m.navbar_mais_acoes()} accessibilityState={{ expanded: false }}>
          <Icon name="Ellipsis" size={14} color={c} />
        </Pressable>
      ) : (
        <>
          <Pressable onPress={() => void copiar()} style={styles.btn} accessibilityRole="button" accessibilityLabel={m.bubble_copiar()}>
            <Icon name="Copy" size={14} color={c} />
          </Pressable>
          <Pressable onPress={() => void compartilhar()} style={styles.btn} accessibilityRole="button" accessibilityLabel={m.bolha_compartilhar()}>
            <Icon name="Share2" size={14} color={c} />
          </Pressable>
          {ouvir ? (
            <Pressable onPress={() => void falar()} style={styles.btn} accessibilityRole="button" accessibilityLabel={m.bubble_ouvir()}
              disabled={voiceActive} accessibilityState={{ disabled: voiceActive }}>
              <Icon name="Volume2" size={14} color={c} />
            </Pressable>
          ) : null}
        </>
      )}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: 0, minHeight: 20 },
  // 44pt de toque sem crescer a linha: a margem negativa devolve a altura extra à conversa.
  btn: { width: 44, height: 44, marginVertical: -12, alignItems: 'center', justifyContent: 'center' },
  fim: { justifyContent: 'flex-end' },
  hora: { fontSize: theme.base.text.xxs },
}));
