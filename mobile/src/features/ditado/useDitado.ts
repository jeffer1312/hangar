import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Platform } from 'react-native';
import {
  AudioModule,
  AudioQuality,
  createAudioPlayer,
  IOSOutputFormat,
  RecordingPresets,
  requestNotificationPermissionsAsync,
  requestRecordingPermissionsAsync,
  setAudioModeAsync,
} from 'expo-audio';
import type { AudioEvents, AudioPlayer, AudioRecorder, RecordingEvents, RecordingOptions, RecordingStatus } from 'expo-audio';
import type { SharedObject } from 'expo';
import { File as FsFile, FileMode } from 'expo-file-system';
import { runtimeVersion } from 'expo-updates';
import { useSharedValue } from 'react-native-reanimated';
import { DICTATION_MAX_MINUTES, novoEstadoVad, passoVad, registrarDiag } from '@hangar/core';
import type { EstadoVad, MotivoFim, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { dictationStyleStore } from './ditadoEstiloStore';
import { beginVoiceDictation } from '../voice/audioSession';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { toBase64 } from '../../ui/base64';
import { PCM_BYTES_PER_MS, pieceWav, startLivePieces, type GrowingFile, type LivePieces, type PiecesHandle } from './livePieces';

const STOP_STATUS_TIMEOUT_MS = 5_000;
// O microfone não espera mais que isto pelo tocador mudo do iPhone; passado o prazo, grava sem ele.
const HOLD_READY_TIMEOUT_MS = 1_000;
// Servidor lento não segura o microfone: passado isto vale o último teto conhecido.
const CEILING_REFRESH_TIMEOUT_MS = 1_000;
// O gravador nativo não muda de duração depois de começar, e o limite da pessoa muda: ele leva o maior possível, que
// segura a gravação quando o sistema suspende os timers do JS.
const NATIVE_CEILING_MS = DICTATION_MAX_MINUTES * 60_000;
const LAST_MINUTE_MS = 60_000;
// O nativo termina pelo `forDuration` um pouco antes do relógio JS: dentro desta folga ainda é o teto.
const CEILING_TOLERANCE_MS = 500;
// O arquivo é sempre um pouco menor que o relógio; só acima disto falta fala mesmo.
const MISSING_AUDIO_MS = 5_000;
// Um aviso por execução do app: repetir a cada gravação vira ruído.
let foregroundOnlyWarned = false;

// O serviço de segundo plano precisa existir no binário, não só na atualização JS.
const backgroundRecording = () => Platform.OS === 'ios'
  || (Platform.OS === 'android' && Number(/^native-(\d+)$/.exec(runtimeVersion ?? '')?.[1]) >= 3);

// O tipo do áudio não resolve a base quando o core do Expo fica aninhado no SDK.
type ManagedRecorder = AudioRecorder & InstanceType<SharedObject<RecordingEvents>>;
type ManagedPlayer = AudioPlayer & InstanceType<SharedObject<AudioEvents>>;

// Montadas na hora de gravar, como antes: ler as constantes do expo-audio ao importar o módulo quebra quem só o importa.
const m4aOptions = (): RecordingOptions => ({ ...RecordingPresets.HIGH_QUALITY, isMeteringEnabled: true });
// iPhone: PCM16 16 kHz mono num WAV que o gravador escreve aos poucos e dá para ler enquanto cresce.
const wavOptions = (): RecordingOptions => ({
  ...m4aOptions(), extension: '.wav', sampleRate: 16000, numberOfChannels: 1, bitRate: 256000,
  ios: { extension: '.wav', outputFormat: IOSOutputFormat.LINEARPCM, audioQuality: AudioQuality.MAX, sampleRate: 16000,
    linearPCMBitDepth: 16, linearPCMIsBigEndian: false, linearPCMIsFloat: false },
});

// iPhone: o expo-audio desliga a sessão de áudio 100 ms depois que qualquer tocador do app pausa ou acaba, e isso
// para o gravador. Ele não desliga enquanto algum tocador toca: este toca silêncio até a gravação acabar.
// `playing`: verdadeiro quando ele passa a tocar; só aí conta para o expo-audio.
function holdAudioSession(): { player: ManagedPlayer; playing: Promise<boolean> } | undefined {
  try {
    // Meio segundo de silêncio; o laço do expo-audio emenda as cópias sem parar.
    const silence = `data:audio/wav;base64,${toBase64(pieceWav(new Uint8Array(16_000)))}`;
    const player = createAudioPlayer(silence, { keepAudioSessionActive: true }) as ManagedPlayer;
    const playing = new Promise<boolean>((resolve) => {
      player.addListener('playbackStatusUpdate', (status) => {
        // Falha de carga não lança: sem este aviso, o ditado voltaria a sair vazio sem rastro.
        if (status.error) registrarDiag({ evento: 'dictation.recording_failed', nivel: 'aviso', codigo: 'session_hold_failed', detalhe: status.error });
        if (status.playing || status.error) resolve(status.playing);
      });
    });
    player.loop = true;
    player.volume = 0;
    player.play();
    return { player, playing };
  } catch (e) {
    registrarDiag({ evento: 'dictation.recording_failed', nivel: 'aviso', codigo: 'session_hold_failed',
      detalhe: e instanceof Error ? e.message : undefined });
    return undefined;
  }
}

function openGrowingFile(uri: string): GrowingFile {
  const handle = new FsFile(uri).open(FileMode.ReadOnly);
  return {
    size: () => handle.size ?? 0,
    read: (offset, length) => { handle.offset = offset; return handle.readBytes(length); },
    close: () => handle.close(),
  };
}

export interface RecordingStop { stoppedAt: number; fileAt: number; durationMs?: number }

/** O limite da gravação em curso, para a faixa de gravação. */
export interface DictationLimit {
  startedAt: number;
  ceilingMs: number;
  /** Falta um minuto ou menos. */
  lastMinute: boolean;
  /** Vale já para esta gravação e fica salvo na máquina dela. */
  change: (minutes: number) => void;
}

interface Opts {
  /** `stop`: quando a parada começou e quando o arquivo ficou pronto (`Date.now()`), para medir até o texto.
   *  `pieces`: pedaços já transcritos durante a fala (só iPhone, só com `pieces` ligado); `null` = caminho de hoje. */
  onFim: (file: File, motivo: MotivoFim, uri: string, stop: RecordingStop, pieces: PiecesHandle | null) => void;
  onErroParada?: (e: Error) => void;
  /** O microfone abriu num WAV: quem registra o arquivo o recupera se o app morrer durante a fala. O .m4a cortado não abre. */
  onStart?: (audio: { uri: string; name: string; mime: string }) => void;
  /** A gravação falhou, mas o gravador deixou um arquivo com alguma coisa. Vem depois do `onErroParada`. */
  onLeftover?: (audio: { uri: string; name: string; mime: string }) => void;
  /** Máquina da conversa: o teto da gravação é o configurado nela. */
  server?: Server | null;
  /** Transcreve em pedaços enquanto a pessoa fala; quem liga organiza o texto no fim (`runDictation`). */
  pieces?: boolean;
  /** Mãos-livres: o silêncio depois da fala encerra a gravação. Desligado, só o botão ou o teto encerram. */
  handsFree?: boolean;
}

interface Recording {
  recorder: ManagedRecorder | null;
  releaseAudio: () => void;
  phase: 'permission' | 'preparing' | 'recording' | 'stopping';
  interrupted: boolean;
  onFim: Opts['onFim'];
  onErroParada: Opts['onErroParada'];
  onLeftover: Opts['onLeftover'];
  reason?: MotivoFim;
  stopping?: Promise<void>;
  finished: Promise<RecordingStatus>;
  error?: Error;
  errorReported?: boolean;
  ceilingMs?: number;
  lastMinute: boolean;
  /** O arquivo em que esta gravação começou: o reinício do áudio do iPhone põe o gravador em outro, vazio. */
  uri?: string | null;
  /** Antes do `record()`: o teto nativo conta a partir dele. */
  recordStartedAt?: number;
  background: boolean;
  subscription?: { remove(): void };
  /** Gravando em WAV (iPhone); falso = o .m4a de hoje. */
  wav: boolean;
  pieces?: LivePieces;
  sessionHold?: ManagedPlayer;
}

// O relógio do gravador para junto com o microfone (ligação no meio). Ele zera quando a gravação acaba: aí, ou sem ele,
// vale o de parede.
function elapsedOf(recording: Recording): number {
  let recorded: unknown;
  if (recording.phase === 'recording') {
    try {
      recorded = (recording.recorder?.getStatus() as { durationMillis?: number } | undefined)?.durationMillis;
    } catch { /* quem lê o estado para decidir a parada registra a falha */ }
  }
  return typeof recorded === 'number' && recorded > 0 ? recorded : Date.now() - (recording.recordStartedAt ?? Date.now());
}

const reachedCeiling = (recording: Recording) => recording.ceilingMs !== undefined
  && elapsedOf(recording) >= recording.ceilingMs - CEILING_TOLERANCE_MS;

function reportRecordingError(recording: Recording, error: unknown) {
  if (recording.errorReported) return;
  recording.errorReported = true;
  try {
    recording.onErroParada?.(error instanceof Error ? error : new Error('ditado_parada_falhou'));
  } catch (callbackError) {
    console.error(callbackError);
  }
}

const recordedAudio = (wav: boolean, uri: string) => (wav ? { uri, name: 'ditado.wav', mime: 'audio/wav' } : { uri, name: 'ditado.m4a', mime: 'audio/m4a' });

function handOverLeftover(recording: Recording, uri: string) {
  if (!recording.onLeftover) return;
  try {
    if (!new FsFile(uri).size) return;
    recording.onLeftover(recordedAudio(recording.wav, uri));
  } catch (e) {
    registrarDiag({ evento: 'dictation.recording_failed', nivel: 'erro', codigo: 'leftover_unreadable', detalhe: e instanceof Error ? e.message : undefined });
  }
}

export function useDitado({ onFim, onErroParada, onStart, onLeftover, server, pieces: piecesWanted = false, handsFree = false }: Opts) {
  const [gravando, setGravando] = useState(false);
  const rms = useSharedValue(0);

  const vadRef = useRef<EstadoVad>(novoEstadoVad());
  const recordingRef = useRef<Recording | null>(null);
  const mountedRef = useRef(true);
  const appStateRef = useRef(AppState.currentState);
  const intervaloRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const inicioRef = useRef<number>(0);
  const [clock, setClock] = useState<Omit<DictationLimit, 'change'> | null>(null);

  const limparTimers = useCallback(() => {
    if (intervaloRef.current) {
      clearInterval(intervaloRef.current);
      intervaloRef.current = null;
    }
  }, []);

  const releaseRecording = useCallback((recording: Recording) => {
    // Sem efeito depois de entregues ao `onFim`: aí quem aborta é quem os recebeu.
    recording.pieces?.abandon('recording_released');
    try {
      recording.subscription?.remove();
    } catch (e) {
      reportRecordingError(recording, e);
    }
    try {
      recording.recorder?.release();
    } catch (e) {
      reportRecordingError(recording, e);
    } finally {
      if (recordingRef.current === recording) recordingRef.current = null;
      recording.releaseAudio();
      // `remove` só tira do registro do expo-audio; quem para o tocador é o `release`.
      recording.sessionHold?.release();
    }
  }, []);

  const finishRecording = useCallback(
    (recording: Recording, motivo: MotivoFim): Promise<void> => {
      recording.interrupted = true;
      if (!recording.reason || motivo === 'escondeu') recording.reason = motivo;
      if (recording.stopping) return recording.stopping;
      // A preparação pendente termina antes de liberar o objeto nativo.
      if (recording.phase !== 'recording' || !recording.recorder) return Promise.resolve();
      const recorder = recording.recorder;
      const stoppedAt = Date.now();
      let durationMs = Math.min(elapsedOf(recording), NATIVE_CEILING_MS);
      recording.phase = 'stopping';
      limparTimers();
      recording.stopping = (async () => {
        let statusTimer: ReturnType<typeof setTimeout> | undefined;
        let leftover: string | null = null;
        try {
          leftover = recording.uri ?? recorder.uri;
          // Sem confirmação nativa, falha em vez de entregar áudio incerto.
          const status = await Promise.race([
            (async () => { await recorder.stop(); return recording.finished; })(),
            new Promise<never>((_, reject) => {
              statusTimer = setTimeout(() => {
                reject(new Error('ditado_parada_falhou', { cause: 'recording_status_timeout' }));
              }, STOP_STATUS_TIMEOUT_MS);
            }),
          ]);
          if (recording.error) throw recording.error;
          const uri = status.url ?? recorder.uri;
          if (!uri) throw new Error('ditado_parada_falhou');
          const res = await fetch(uri);
          const blob = await res.blob();
          if (recording.error) throw recording.error;
          const file = recording.wav ? new File([blob], 'ditado.wav', { type: 'audio/wav' })
            : new File([blob], 'ditado.m4a', { type: 'audio/m4a' });
          const fileAt = Date.now();
          // Do fim que aconteceu com o app suspenso só se sabe a hora em que ele voltou; no WAV, o tamanho diz quanto foi.
          const heardMs = blob.size / PCM_BYTES_PER_MS;
          if (recording.wav && durationMs - heardMs > MISSING_AUDIO_MS) {
            durationMs = heardMs;
            if (recording.reason === 'teto' && heardMs < recording.ceilingMs! - MISSING_AUDIO_MS) recording.reason = 'escondeu';
          }
          // Gravação parada: o arquivo está completo e o resto sai daqui.
          const pieces = recording.pieces?.finish() ?? null;
          leftover = null;
          recording.onFim(file, recording.reason ?? motivo, uri, { stoppedAt, fileAt, durationMs }, pieces);
        } catch (e) {
          reportRecordingError(recording, e);
        } finally {
          if (statusTimer !== undefined) clearTimeout(statusTimer);
          releaseRecording(recording);
          // Depois de soltar o gravador: é aí que ele fecha o arquivo que a parada não confirmou.
          if (leftover) handOverLeftover(recording, leftover);
          if (mountedRef.current) {
            setGravando(false);
            setClock(null);
            rms.value = 0;
          }
        }
      })();
      return recording.stopping;
    },
    [limparTimers, releaseRecording, rms],
  );

  const parar = useCallback((motivo: MotivoFim) => {
    const recording = recordingRef.current;
    return recording ? finishRecording(recording, motivo) : Promise.resolve();
  }, [finishRecording]);

  const pararRef = useRef(parar);
  pararRef.current = parar;

  // Aplica o limite à gravação em curso; quem para nele é o intervalo que lê o microfone.
  const applyCeiling = useCallback((recording: Recording, ceilingMs: number) => {
    recording.ceilingMs = ceilingMs;
    recording.lastMinute = false;
    if (mountedRef.current) setClock({ startedAt: Date.now() - elapsedOf(recording), ceilingMs, lastMinute: false });
  }, []);

  const changeLimit = useCallback((minutes: number) => {
    const recording = recordingRef.current;
    const chosen = minutes * 60_000;
    // O menu aberto desde antes pode oferecer um tempo que acabou de passar.
    if (!recording || recording.phase !== 'recording' || chosen <= elapsedOf(recording)) return;
    applyCeiling(recording, chosen);
    const styleStore = dictationStyleStore(server);
    styleStore.getState().saveCeiling(minutes).catch((e: unknown) => {
      const saved = styleStore.getState().ceilingMs;
      toast.erro(m.dictation_limit_save_failed({ n: saved / 60_000, error: e instanceof Error ? e.message : '' }).trim());
      // A gravação que já passou do limite salvo fica com o escolhido: voltar a pararia no meio da fala.
      if (recordingRef.current === recording && recording.phase === 'recording' && recording.ceilingMs === chosen
        && elapsedOf(recording) < saved) applyCeiling(recording, saved);
    });
  }, [applyCeiling, server]);

  const iniciar = useCallback(async () => {
    if (recordingRef.current || !mountedRef.current || appStateRef.current !== 'active') return;
    let complete!: (status: RecordingStatus) => void;
    const finished = new Promise<RecordingStatus>((resolve) => { complete = resolve; });
    const recording: Recording = {
      recorder: null, releaseAudio: beginVoiceDictation(),
      phase: 'permission', interrupted: false, onFim, onErroParada, onLeftover, finished, background: false, wav: false, lastMinute: false,
    };
    recordingRef.current = recording;
    try {
      const perm = await requestRecordingPermissionsAsync();
      if (recording.interrupted) return;
      if (!perm.granted) throw new Error('permission_denied');
      let background = backgroundRecording();
      if (background && Platform.OS === 'android' && Number(Platform.Version) >= 33) {
        const notifications = await requestNotificationPermissionsAsync();
        if (recording.interrupted) return;
        // Sem a notificação do serviço, grava só com o app na frente.
        background = notifications.granted;
        if (!background) {
          registrarDiag({ evento: 'dictation.background_unavailable', nivel: 'aviso', codigo: 'notifications_denied' });
          if (!foregroundOnlyWarned) { foregroundOnlyWarned = true; toast.aviso(m.composer_ditado_so_na_frente()); }
        }
      }
      recording.background = background;
      recording.phase = 'preparing';
      await setAudioModeAsync({ allowsRecording: true, playsInSilentMode: true, allowsBackgroundRecording: background });
      if (recording.interrupted) return;
      // Antes de preparar o gravador: o tocador leva um instante carregando até contar como tocando.
      const hold = Platform.OS === 'ios' ? holdAudioSession() : undefined;
      recording.sessionHold = hold?.player;

      const onStatus = (status: RecordingStatus) => {
        if (status.hasError || status.mediaServicesDidReset) {
          if (!recording.error) {
            registrarDiag({ evento: 'dictation.recording_failed', nivel: 'erro',
              codigo: status.mediaServicesDidReset ? 'media_services_reset' : 'recording_error', detalhe: status.error ?? undefined });
            recording.error = new Error(m.composer_falha_gravacao());
          }
          recording.interrupted = true;
        }
        if (status.isFinished || recording.error) {
          complete(status);
          // Sem parada pedida, só é teto se o `forDuration` venceu; antes disso o sistema interrompeu.
          if (recording.phase === 'recording') void finishRecording(recording, !recording.error && reachedCeiling(recording) ? 'teto' : 'escondeu');
        }
      };
      // O hook do Expo libera no unmount antes da parada assíncrona; este objeto vive até a leitura.
      const create = (options: RecordingOptions) => {
        const created = new AudioModule.AudioRecorder({
          ...options,
          ...(Platform.OS === 'ios' ? options.ios : Platform.OS === 'android' ? options.android : options.web),
        }) as ManagedRecorder;
        recording.recorder = created;
        recording.subscription = created.addListener('recordingStatusUpdate', onStatus);
        return created;
      };
      // Convidado não alcança a rota dos pedaços. Sem pedaços, o WAV só dobraria a subida.
      const piecesServer = piecesWanted && server && !server.invite && !server.inviteEnded && !server.removed && !server.ephemeral
        ? { ...server } : null;
      // iPhone com pedaços grava em WAV; o que não abre volta ao .m4a de hoje, sem pedaços.
      const prepare = async (): Promise<ManagedRecorder> => {
        if (Platform.OS === 'ios' && piecesServer) {
          try {
            const wav = create(wavOptions());
            await wav.prepareToRecordAsync();
            recording.wav = true;
            return wav;
          } catch (e) {
            registrarDiag({ evento: 'dictation.wav_unavailable', nivel: 'aviso', codigo: 'wav_prepare_failed',
              detalhe: e instanceof Error ? e.message : undefined });
            recording.subscription?.remove();
            recording.recorder?.release();
            recording.subscription = undefined;
            recording.recorder = null;
          }
        }
        const created = create(m4aOptions());
        await created.prepareToRecordAsync();
        return created;
      };
      const styleStore = dictationStyleStore(server);
      let refreshTimer: ReturnType<typeof setTimeout> | undefined;
      const refreshed = Promise.race([
        styleStore.getState().refreshCeiling().then(() => true),
        new Promise<false>((resolve) => { refreshTimer = setTimeout(() => resolve(false), CEILING_REFRESH_TIMEOUT_MS); }),
      ]);
      let holdTimer: ReturnType<typeof setTimeout> | undefined;
      const holdPlaying = hold ? Promise.race([
        hold.playing,
        new Promise<false>((resolve) => { holdTimer = setTimeout(() => resolve(false), HOLD_READY_TIMEOUT_MS); }),
      ]) : Promise.resolve(true);
      let recorder: ManagedRecorder;
      try {
        let fresh: boolean;
        let held: boolean;
        [recorder, fresh, held] = await Promise.all([prepare(), refreshed, holdPlaying]);
        if (!fresh) registrarDiag({ evento: 'dictation.ceiling_stale', nivel: 'aviso', codigo: 'ceiling_refresh_timeout' });
        if (!held) registrarDiag({ evento: 'dictation.recording_failed', nivel: 'aviso', codigo: 'session_hold_not_playing' });
      } finally {
        clearTimeout(refreshTimer);
        clearTimeout(holdTimer);
      }
      if (recording.interrupted) return;
      const ceilingMs = styleStore.getState().ceilingMs;
      recording.ceilingMs = ceilingMs;
      recording.recordStartedAt = Date.now();
      recorder.record({ forDuration: NATIVE_CEILING_MS / 1000 });
      if (recording.interrupted) return;
      recording.phase = 'recording';
      vadRef.current = novoEstadoVad();
      inicioRef.current = Date.now();
      setGravando(true);
      rms.value = 0;
      // App fora da frente segue o caminho de hoje.
      const uri = recorder.uri;
      recording.uri = uri;
      if (recording.wav && uri) onStart?.(recordedAudio(true, uri));
      if (recording.wav && piecesServer && uri && appStateRef.current === 'active') {
        recording.pieces = startLivePieces({
          server: piecesServer, open: () => openGrowingFile(uri),
          onFail: (codigo, detalhe) => registrarDiag({ evento: 'dictation.pieces_fallback', nivel: 'aviso', codigo, detalhe }),
        });
      }

      applyCeiling(recording, ceilingMs);

      // O silêncio só encerra com o mãos-livres ligado; fora da tela, a fala que termina encerra como
      // 'escondeu', que guarda o áudio sem envio. Sem mãos-livres, só o toque ou o teto encerram.
      intervaloRef.current = setInterval(() => {
        const hidden = appStateRef.current !== 'active';
        const st = recorder.getStatus();
        const dB = (st as unknown as { metering?: number }).metering;
        let rmsVal = 0;
        let raw = 0;
        if (typeof dB === 'number' && Number.isFinite(dB)) {
          raw = Math.pow(10, dB / 20);
          if (!Number.isFinite(raw)) raw = 0;
          // O relógio do gravador anda junto com os bytes do arquivo; sem ele, o tempo desde o início.
          const recorded = (st as unknown as { durationMillis?: number }).durationMillis;
          recording.pieces?.feed(typeof recorded === 'number' ? recorded : Date.now() - inicioRef.current, raw);
          // para exibição, amplia como no front (*5) para a barra não ficar invisível
          rmsVal = Math.min(1, raw * 5);
          // VAD usa o raw (0..1), não o ampliado
          if (handsFree && passoVad(vadRef.current, raw, Date.now()) === 'encerra') {
            void finishRecording(recording, hidden ? 'escondeu' : 'silencio');
            return;
          }
        } else {
          // sem metering (Android sem suporte ou falha) → VAD desligado, só botão/teto
          rmsVal = 0;
        }
        rms.value = rmsVal;
        const left = recording.ceilingMs! - elapsedOf(recording);
        if (left <= 0) { void finishRecording(recording, 'teto'); return; }
        if (left <= LAST_MINUTE_MS && !recording.lastMinute) {
          recording.lastMinute = true;
          haptic.attention();
          if (mountedRef.current) setClock((current) => current && { ...current, lastMinute: true });
        }
      }, 55);
    } catch (e) {
      if (recording.error) reportRecordingError(recording, recording.error);
      else throw e;
    } finally {
      if (recording.phase === 'permission' || recording.phase === 'preparing') {
        try {
          if (recording.error) reportRecordingError(recording, recording.error);
        } finally {
          releaseRecording(recording);
        }
      }
    }
  }, [onFim, onErroParada, onStart, onLeftover, server, piecesWanted, handsFree, finishRecording, releaseRecording, applyCeiling, rms]);

  useEffect(() => {
    mountedRef.current = true;
    const sub = AppState.addEventListener('change', (next) => {
      appStateRef.current = next;
      const recording = recordingRef.current;
      if (!recording || recording.phase === 'permission') return;
      if (next !== 'active') {
        vadRef.current = novoEstadoVad();
        // Fora da frente o sistema pode suspender o JS no meio de um pedaço: o arquivo inteiro é mais seguro.
        recording.pieces?.abandon('background');
        if (recording.phase !== 'recording' || !recording.background) void pararRef.current('escondeu');
      } else if (recording.phase === 'recording' && recording.recorder) {
        // Com os timers do JS suspensos o limite pode ter passado: para agora, com tudo o que foi gravado. E uma interrupção
        // real do microfone não pode deixar a onda fingindo que ainda capta, nem contar como limite.
        try {
          const cut = recording.recorder.getStatus().isRecording === false;
          if (cut || elapsedOf(recording) >= recording.ceilingMs!) void pararRef.current(reachedCeiling(recording) ? 'teto' : 'escondeu');
          else setClock((current) => current && { ...current, startedAt: Date.now() - elapsedOf(recording) });
        } catch (error) {
          registrarDiag({ evento: 'dictation.recording_failed', nivel: 'erro', codigo: 'recording_status_failed' });
          recording.error = error instanceof Error ? error : new Error(m.composer_falha_gravacao());
          void pararRef.current('escondeu');
        }
      }
    });
    return () => {
      sub.remove();
      mountedRef.current = false;
      void pararRef.current('escondeu');
    };
  }, []);

  const limit = useMemo<DictationLimit | null>(() => clock && { ...clock, change: changeLimit }, [clock, changeLimit]);
  return { gravando, rms, iniciar, parar, limit };
}
