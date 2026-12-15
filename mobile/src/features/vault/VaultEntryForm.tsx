import { useEffect, useState } from 'react';
import { AppState, Pressable, Text, TextInput, View } from 'react-native';
import Animated, { FadeIn, FadeOut, LinearTransition, useReducedMotion } from 'react-native-reanimated';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { VaultPolicy, VaultRequest } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors } from '../config/colors';
import { parseVaultOrigin } from './requestFormat';
import {
  VaultEmblem,
  VaultErrorBanner,
  VaultOriginPill,
  VaultPillButton,
  VaultSegmented,
} from './VaultPasskeyParts';
import * as m from '@hangar/core/src/paraglide/messages';

type EntryMode = 'keep' | 'once';

const EYE_HIT_SLOP = { top: 6, bottom: 6, left: 6, right: 6 };
const PASTE_HIT_SLOP = { top: 10, bottom: 10, left: 8, right: 8 };

/** Pedido de senha nova no estilo iOS Passkey (A1): motivo no subtítulo, senha full-width com Colar + olho e grupo único Nome/Política. */
export function VaultEntryForm({
  request,
  busy,
  confirmed,
  error,
  onSave,
  onDecline,
}: {
  request: Pick<VaultRequest, 'label' | 'origin' | 'reason' | 'placeholder'>;
  busy: boolean;
  confirmed: boolean;
  error: string;
  onSave: (payload: { password: string; keep: boolean; name?: string; policy?: VaultPolicy }) => void;
  onDecline: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const reduced = useReducedMotion();
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [mode, setMode] = useState<EntryMode>('keep');
  const [name, setName] = useState(request.label ?? '');
  const [policy, setPolicy] = useState<VaultPolicy>('ask');

  // Oculta a senha revelada antes de o sistema tirar o snapshot do App Switcher.
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => {
      if (state !== 'active') setShowPassword(false);
    });
    return () => { sub.remove(); };
  }, []);

  useEffect(() => {
    if (!confirmed) return;
    setShowPassword(false);
    setPassword('');
  }, [confirmed]);

  const { machine, session } = parseVaultOrigin(request.origin);
  const keep = mode === 'keep';
  const locked = busy || confirmed;

  const pasteClipboard = async () => {
    if (locked) return;
    try {
      const value = await Clipboard.getStringAsync();
      if (value) {
        setPassword(value);
        haptic.selection();
      }
    } catch {
      haptic.error();
    }
  };

  const submit = () => {
    if (!password || locked) return;
    onSave({
      password,
      keep,
      name: keep ? name.trim() || undefined : undefined,
      policy: keep ? policy : undefined,
    });
  };

  const policies: readonly [VaultPolicy, string, string][] = [
    ['ask', m.vault_app_policy_ask(), m.vault_app_policy_ask_help()],
    ['free', m.vault_app_policy_free(), m.vault_app_policy_free_help()],
  ];

  return (
    <View style={styles.root}>
      <View style={styles.hero}>
        <VaultEmblem size="md" subIcon="Plus" />
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]}>
          {request.label || m.vault_app_request_entry()}
        </Text>
        <VaultOriginPill session={session} machine={machine} />
        {request.reason ? (
          <Text selectable style={[styles.reason, { color: c.muted }]}>{request.reason}</Text>
        ) : null}
      </View>

      <View style={[styles.passwordBox, { backgroundColor: c.inset, borderColor: c.borderStrong }]}>
        <TextInput
          value={password}
          onChangeText={setPassword}
          editable={!locked}
          secureTextEntry={!showPassword}
          autoCapitalize="none"
          autoCorrect={false}
          autoComplete="off"
          textContentType="none"
          accessibilityLabel={m.vault_app_field_password()}
          placeholder={request.placeholder || m.vault_app_password_placeholder()}
          placeholderTextColor={c.faint}
          style={[styles.passwordInput, password ? styles.passwordMono : null, { color: c.text }]}
        />
        {!password && !locked ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={m.vault_app_paste()}
            hitSlop={PASTE_HIT_SLOP}
            onPress={() => void pasteClipboard()}
            style={[styles.pasteChip, { backgroundColor: c.accentDim }]}
          >
            <Text style={[styles.pasteText, { color: c.accentText }]}>{m.vault_app_paste()}</Text>
          </Pressable>
        ) : null}
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={showPassword ? m.vault_app_hide() : m.vault_app_reveal()}
          hitSlop={EYE_HIT_SLOP}
          disabled={locked}
          onPress={() => {
            haptic.selection();
            setShowPassword((v) => !v);
          }}
          style={styles.eyeButton}
        >
          <Icon name={showPassword ? 'EyeOff' : 'Eye'} size={18} color={c.faint} />
        </Pressable>
      </View>

      <VaultSegmented
        value={mode}
        disabled={locked}
        options={[
          ['keep', m.vault_app_keep()],
          ['once', m.vault_app_once()],
        ]}
        onChange={setMode}
      />

      {keep ? (
        <Animated.View
          entering={reduced ? undefined : FadeIn.duration(180)}
          exiting={reduced ? undefined : FadeOut.duration(120)}
          layout={reduced ? undefined : LinearTransition.duration(200)}
          style={[styles.saveGroup, { backgroundColor: theme.tokens.fillSubtle, borderColor: c.border }]}
        >
          <View style={[styles.nameRow, { borderBottomColor: c.border }]}>
            <Text style={[styles.nameLabel, { color: c.faint }]}>{m.vault_app_field_name()}</Text>
            <TextInput
              value={name}
              onChangeText={setName}
              editable={!locked}
              autoCapitalize="none"
              autoCorrect={false}
              accessibilityLabel={m.vault_app_field_name()}
              placeholderTextColor={c.faint}
              style={[styles.nameInput, { color: c.text }]}
            />
          </View>
          {policies.map(([key, title, help], i) => {
            const selected = policy === key;
            return (
              <Pressable
                key={key}
                accessibilityRole="radio"
                accessibilityLabel={title}
                accessibilityHint={help}
                accessibilityState={{ checked: selected, disabled: locked }}
                disabled={locked}
                onPress={() => {
                  if (selected) return;
                  haptic.selection();
                  setPolicy(key);
                }}
                style={({ pressed }) => [
                  styles.policyRow,
                  i > 0 ? { borderTopWidth: 1, borderTopColor: c.border } : null,
                  pressed ? { backgroundColor: c.hover } : null,
                ]}
              >
                <View style={styles.policyTexts}>
                  <Text style={[styles.policyTitle, { color: c.text }]}>{title}</Text>
                  <Text style={[styles.policyHelp, { color: c.faint }]}>{help}</Text>
                </View>
                <View
                  style={[
                    styles.radio,
                    selected
                      ? { backgroundColor: c.accent, borderColor: c.accent }
                      : { borderColor: c.borderStrong },
                  ]}
                >
                  {selected ? <Icon name="Check" size={12} color={theme.tokens.text.inverse} /> : null}
                </View>
              </Pressable>
            );
          })}
        </Animated.View>
      ) : (
        <Animated.View entering={reduced ? undefined : FadeIn.duration(160)}>
          <Text style={[styles.onceHint, { color: c.faint }]}>{m.vault_app_once_hint()}</Text>
        </Animated.View>
      )}

      <VaultErrorBanner text={error} />

      <View style={styles.actions}>
        <VaultPillButton
          label={keep ? m.vault_app_save_and_send() : m.vault_app_send_once()}
          confirmedLabel={keep ? m.vault_app_saved() : m.vault_app_sent_once()}
          icon="Check"
          variant="primary"
          disabled={!password}
          busy={busy}
          confirmed={confirmed}
          onPress={submit}
        />
        <VaultPillButton
          label={m.vault_app_decline()}
          variant="tonalDanger"
          disabled={locked}
          onPress={onDecline}
        />
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { gap: theme.base.space[3] },
  hero: { alignItems: 'center', gap: theme.base.space[1.5], paddingBottom: theme.base.space[0.5] },
  title: {
    fontSize: theme.base.text.lg,
    fontWeight: theme.base.weight.bold,
    textAlign: 'center',
  },
  reason: {
    fontSize: theme.base.text.xs,
    lineHeight: 19,
    textAlign: 'center',
    paddingHorizontal: theme.base.space[2],
    paddingTop: theme.base.space[0.5],
  },
  passwordBox: {
    minHeight: 52,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    paddingLeft: theme.base.space[3],
    paddingRight: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
  },
  passwordInput: {
    flex: 1,
    minWidth: 0,
    minHeight: 44,
    fontSize: theme.base.text.sm,
  },
  passwordMono: { fontFamily: theme.base.fontMono },
  pasteChip: {
    paddingVertical: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
  },
  pasteText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  eyeButton: { width: 34, height: 34, alignItems: 'center', justifyContent: 'center' },
  saveGroup: {
    borderRadius: theme.base.radius.lg,
    borderCurve: 'continuous',
    borderWidth: 1,
    overflow: 'hidden',
  },
  nameRow: {
    minHeight: 48,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
    borderBottomWidth: 1,
  },
  nameLabel: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  nameInput: {
    flex: 1,
    minWidth: 0,
    minHeight: 44,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
    textAlign: 'right',
  },
  policyRow: {
    minHeight: 56,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[3],
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[4],
  },
  policyTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  policyTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  policyHelp: { fontSize: theme.base.text.xxs, lineHeight: 17 },
  radio: {
    width: 22,
    height: 22,
    borderRadius: theme.base.radius.full,
    borderWidth: 1.5,
    alignItems: 'center',
    justifyContent: 'center',
    flexShrink: 0,
  },
  onceHint: {
    fontSize: theme.base.text.xxs,
    lineHeight: 18,
    textAlign: 'center',
    paddingHorizontal: theme.base.space[2],
  },
  actions: { gap: theme.base.space[2], paddingTop: theme.base.space[1] },
}));
