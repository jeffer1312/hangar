import { useEffect, useState } from 'react';
import { Pressable, Share, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import * as Clipboard from 'expo-clipboard';
import { exceptionTypeName, onFatalErrorChanged, readFatalErrorState, signalName, type NativeCrash } from '../../net/fatalErrors';
import { toast } from '../../ui/Toast';
import { SectionCard } from './SectionCard';
import { SettingsRow } from './SettingsRow';
import { InfoNotice } from './InfoNotice';
import * as m from '@hangar/core/src/paraglide/messages';

// Legível na tela; copiar e exportar continuam com o relatório inteiro.
function nativeLines(native: NativeCrash): string[] {
  const named = (name: string | undefined, value: number) => name ? `${name} (${value})` : String(value);
  const lines: string[] = [];
  if (native.exceptionType !== undefined) {
    const code = native.exceptionCode === undefined ? '' : ` · ${native.exceptionCode}`;
    lines.push(m.native_last_error_native_exception({ value: named(exceptionTypeName(native.exceptionType), native.exceptionType) + code }));
  }
  if (native.signal !== undefined) lines.push(m.native_last_error_native_signal({ value: named(signalName(native.signal), native.signal) }));
  if (native.terminationReason) lines.push(m.native_last_error_native_reason({ value: native.terminationReason }));
  const objc = [native.exceptionClass, native.exceptionName].filter(Boolean).join(' · ');
  if (objc) lines.push(m.native_last_error_native_objc({ value: objc }));
  if (native.frames.length) lines.push('', m.native_last_error_native_frames(), ...native.frames);
  return lines;
}

export function LastErrorSection() {
  const read = () => {
    try { const state = readFatalErrorState(); return { report: state?.report ?? null, pending: state?.pending ?? false, failed: false }; }
    catch { return { report: null, pending: false, failed: true }; }
  };
  const [saved, setSaved] = useState(read);
  // O iOS entrega a queda nativa quando quer, inclusive com esta tela aberta.
  useEffect(() => onFatalErrorChanged(() => setSaved(read())), []);
  const text = saved.report ? JSON.stringify(saved.report, null, 2) : '';
  const native = saved.report?.kind === 'native' ? saved.report.native : undefined;
  const copy = async () => {
    try { await Clipboard.setStringAsync(text); toast.ok(m.toast_copiado()); }
    catch { toast.erro(m.native_last_error_copy_failed()); }
  };
  const share = async () => {
    try { await Share.share({ message: text }); }
    catch { toast.erro(m.native_last_error_export_failed()); }
  };
  return (
    <SectionCard icon="Info" title={m.native_last_error_title()}>
      {saved.report ? (
        <>
          <SettingsRow title={saved.report.name} description={native ? m.native_last_error_native_privacy() : m.native_last_error_privacy()}>
            <Text selectable style={styles.report}>{native ? nativeLines(native).join('\n') : text}</Text>
            <Text style={styles.status}>{saved.pending ? m.native_last_error_not_sent() : m.native_last_error_sent()}</Text>
            <View style={styles.actions}>
              <Pressable accessibilityRole="button" accessibilityLabel={m.native_last_error_copy()} onPress={copy} style={styles.action}>
                <Text style={styles.actionText}>{m.native_last_error_copy()}</Text>
              </Pressable>
              <Pressable accessibilityRole="button" accessibilityLabel={m.native_last_error_export()} onPress={share} style={styles.action}>
                <Text style={styles.actionText}>{m.native_last_error_export()}</Text>
              </Pressable>
            </View>
          </SettingsRow>
        </>
      ) : saved.failed ? <InfoNotice text={m.native_last_error_read_failed()} />
        : <SettingsRow title={m.native_last_error_empty()} />}
    </SectionCard>
  );
}

const styles = StyleSheet.create(theme => ({
  report: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs, color: theme.tokens.text.primary },
  status: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[3] },
  action: { minHeight: 44, paddingHorizontal: theme.base.space[3], justifyContent: 'center' },
  actionText: { fontSize: theme.base.text.sm, color: theme.tokens.accent.base },
}));
