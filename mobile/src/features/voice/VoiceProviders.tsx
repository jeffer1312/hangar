import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { LiveVoiceProvider } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { superficie } from '../../theme/superficie';
import { GoogleMark } from '../connect/GoogleMark';
import * as m from '@hangar/core/src/paraglide/messages';

type Voice = 'codex' | 'google';

export const PROVIDER_REASONS: Record<string, () => string> = {
  codex_missing: m.live_voice_error_codex_missing,
  no_account: m.live_voice_error_no_account,
  google_missing: m.live_voice_error_google_missing,
  google_signed_out: m.live_voice_error_google_signed_out,
  google_checking: m.live_voice_google_checking,
};

function Card({ voice, lines, on, available, disabled, onPress }: {
  voice: Voice; lines: string[]; on: boolean; available: boolean; disabled: boolean; onPress: () => void;
}) {
  const { theme } = useUnistyles();
  const name = voice === 'google' ? 'Google' : 'Codex';
  const blocked = disabled || !available;
  return (
    <Pressable onPress={() => { if (!on) onPress(); }} disabled={blocked} accessibilityRole="radio"
      accessibilityLabel={[name, ...lines].join(', ')} accessibilityState={{ checked: on, selected: on, disabled: blocked }}
      style={[styles.card, on && styles.cardOn, !available && !on && styles.off]}>
      <View style={styles.head}>
        {voice === 'google' ? <GoogleMark size={18} /> : <ProviderGlyph provider="codex" size={18} inline color={theme.tokens.text.primary} />}
        <Text style={styles.name} numberOfLines={1}>{name}</Text>
        <View style={[styles.mark, on && styles.markOn]}>{on ? <Icon name="Check" size={13} color={theme.ink.onAction} /> : null}</View>
      </View>
      {lines.map(line => <Text key={line} style={styles.line} numberOfLines={2}>{line}</Text>)}
    </Pressable>
  );
}

/** Quem fala na chamada. `account`: nome da conta Codex escolhida; vazio, a padrão. */
export function VoiceProviders({ providers, chosen, account, disabled, onChoose, onSignIn }: {
  providers: LiveVoiceProvider[]; chosen: Voice; account: string; disabled: boolean; onChoose: (voice: Voice) => void; onSignIn: () => void;
}) {
  const { theme } = useUnistyles();
  const row = (voice: Voice) => providers.find(p => p.id === voice);
  const lines: Record<Voice, string[]> = {
    codex: [account ? m.live_voice_provider_account({ account }) : m.live_voice_provider_account_default(), m.live_voice_provider_codex_plan()],
    google: [m.live_voice_provider_google_account()],
  };
  return <>
    <View style={styles.row} accessibilityRole="radiogroup" accessibilityLabel={m.live_voice_provider()}>
      {(['codex', 'google'] as const).map(voice => <Card key={voice} voice={voice} lines={lines[voice]} on={chosen === voice}
        available={row(voice)?.available === true} disabled={disabled} onPress={() => onChoose(voice)} />)}
    </View>
    {(['codex', 'google'] as const).map(voice => {
      const reason = row(voice)?.reason;
      const text = reason ? PROVIDER_REASONS[reason]?.() : undefined;
      if (!text) return null;
      if (reason === 'google_checking') return <Text key={voice} style={styles.line}>{text}</Text>;
      return <View key={voice} style={styles.notice}>
        <Icon name="TriangleAlert" size={16} color={theme.tokens.status.warning} />
        <Text style={styles.noticeText}>{text}</Text>
        {reason === 'google_signed_out' ? <Pressable onPress={onSignIn} accessibilityRole="button" accessibilityLabel={m.live_voice_google_sign_in()} style={styles.link}>
          <Text style={styles.linkText}>{m.live_voice_google_sign_in()}</Text>
        </Pressable> : null}
      </View>;
    })}
  </>;
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', gap: theme.base.space[2] },
  card: { flex: 1, minWidth: 0, gap: theme.base.space[0.5], padding: theme.base.space[3], borderRadius: theme.base.radius.md, borderCurve: 'continuous',
    borderWidth: 1.5, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme) },
  cardOn: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.dim },
  off: { opacity: 0.55 },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginBottom: theme.base.space[1] },
  name: { flex: 1, ...theme.type.label, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary },
  mark: { width: 20, height: 20, borderRadius: theme.base.radius.full, borderWidth: 1.5, borderColor: theme.tokens.border.default,
    alignItems: 'center', justifyContent: 'center' },
  markOn: { borderColor: theme.tokens.accent.base, backgroundColor: theme.tokens.accent.base },
  line: { ...theme.type.meta, color: theme.tokens.text.secondary },
  notice: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.md, borderWidth: 1, borderColor: theme.tokens.status.warning, backgroundColor: superficie(theme) },
  noticeText: { flex: 1, minWidth: 160, ...theme.type.meta, color: theme.tokens.text.primary },
  link: { minHeight: 44, justifyContent: 'center' },
  linkText: { ...theme.type.label, color: theme.tokens.accent.base },
}));
