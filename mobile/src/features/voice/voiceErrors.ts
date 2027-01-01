import * as m from '@hangar/core/src/paraglide/messages';

const ERRORS: Record<string, () => string> = {
  disabled: m.live_voice_error_disabled,
  codex_missing: m.live_voice_error_codex_missing,
  account_missing: m.live_voice_error_account_missing,
  account_without_voice: m.live_voice_error_account_without_voice,
  unknown_account: m.live_voice_error_account_missing,
  connection_lost: m.live_voice_error_connection_lost,
  microphone: m.native_live_voice_error_microphone,
  playback: m.native_live_voice_error_playback,
  notifications_permission: m.native_live_voice_error_notifications_permission,
  audio_interrupted: m.native_live_voice_error_audio_interrupted,
  focus_lost: m.native_live_voice_error_focus_lost,
  foreground_required: m.native_live_voice_error_foreground_required,
  dictation_active: m.native_live_voice_error_dictation_active,
  audio_levels_unavailable: m.native_live_voice_error_audio_levels_unavailable,
  audio_restore: m.native_live_voice_error_audio_restore,
  opening_timeout: m.native_live_voice_error_opening_timeout,
  timeout: m.live_voice_error_timeout,
  taken: m.live_voice_taken,
  busy: m.live_voice_busy,
  owner_took_call: m.live_voice_owner_took_call,
  no_account: m.live_voice_error_no_account,
  google_checking: m.live_voice_google_checking,
  google_missing: m.live_voice_error_google_missing,
  google_signed_out: m.live_voice_error_google_signed_out,
  google_terms: m.live_voice_error_google_terms,
  google_open: m.live_voice_error_google_open,
  google_closed: m.live_voice_error_google_closed,
};

/** Por que um fornecedor não liga agora (`LiveVoiceProvider.reason`). */
export const liveVoiceReasonText = (reason: string): string | undefined => ERRORS[reason]?.();

/** A falha de rede pesa mais na voz do Google, que passa pelo servidor: o texto diz o que conferir. */
export const liveVoiceErrorText = (code: string, google: boolean): string =>
  (code === 'network' && google ? m.live_voice_error_google_network : ERRORS[code] ?? m.live_voice_error_failed)();

/** O detalhe do servidor; some onde ele só repete o texto do código. */
export const liveVoiceErrorDetail = ({ code, detail }: { code: string; detail?: string }, google: boolean): string | undefined =>
  code === 'account_without_voice' || code === 'network' && google ? undefined : detail;
