import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Switch, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { Stack } from 'expo-router';
import { getCoordinationBeta, saveCoordinationBeta } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { useSettingsColors } from '../../src/features/config/colors';
import { useActiveSettingsServer } from '../../src/features/config/SettingsHeader';
import { useServers } from '../../src/stores/servers';
import { useAparencia } from '../../src/stores/aparencia';
import { chooseHideChildren } from '../../src/features/sessions/hideChildren';
import { useCoordinationBeta } from '../../src/stores/coordinationBeta';
import { superficie } from '../../src/theme/superficie';
import { haptic } from '../../src/ui/haptics';

export default function BetaSettings() {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const active = useActiveSettingsServer();
  const server = useServers((s) => {
    if (active) return s.servers.find((x) => x.id === active.id && !x.invite);
    const current = s.active();
    return current && !current.invite ? current : s.servers.find((x) => !x.invite);
  });
  const [enabled, setEnabled] = useState<boolean | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const generation = useRef(0);
  const hideChildren = useAparencia((s) => s.hideChildSessions);
  const [hideError, setHideError] = useState<string | null>(null);

  const load = useCallback(() => {
    const req = ++generation.current;
    setSaving(false);
    if (!server) {
      setEnabled(null);
      setError(null);
      return;
    }
    setEnabled(null);
    setError(null);
    const serverId = server.id;
    void getCoordinationBeta(server)
      .then((res) => {
        useCoordinationBeta.getState().setServerEnabled(serverId, res.enabled);
        if (generation.current !== req) return;
        setEnabled(res.enabled);
      })
      .catch((err) => {
        if (generation.current !== req) return;
        setError(err instanceof Error ? err.message : String(err));
        setEnabled(null);
      });
  }, [server?.id, server?.baseUrl, server?.token]);

  useEffect(() => {
    load();
    return () => { generation.current += 1; };
  }, [load]);

  const toggle = (next: boolean) => {
    if (!server || saving || enabled === null) return;
    const req = ++generation.current;
    const serverId = server.id;
    haptic.selection();
    const prev = enabled;
    setEnabled(next);
    setSaving(true);
    setError(null);
    void saveCoordinationBeta(server, next)
      .then((res) => {
        useCoordinationBeta.getState().setServerEnabled(serverId, res.enabled);
        if (generation.current !== req) return;
        setEnabled(res.enabled);
        haptic.success();
      })
      .catch((err) => {
        if (generation.current !== req) return;
        setEnabled(prev);
        setError(err instanceof Error ? err.message : String(err));
        haptic.error();
      })
      .finally(() => {
        if (generation.current === req) setSaving(false);
      });
  };

  return (
    <Pagina>
      <Stack.Screen options={{ title: m.native_settings_page_beta() }} />
      <Text style={[styles.lead, { color: c.muted }]}>{m.native_settings_beta_lead()}</Text>
      {!server ? (
        <InfoNotice text={m.native_server_loading()} />
      ) : (
        <View style={[styles.card, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
          <View style={styles.row}>
            <View style={styles.textWrap}>
              <Text style={[styles.label, { color: c.text }]}>{m.native_settings_coordination_beta()}</Text>
              <Text
                style={[styles.hint, { color: error ? theme.tokens.status.error : c.muted }]}
                accessibilityRole={error ? 'alert' : undefined}
              >
                {error ?? m.native_settings_coordination_beta_hint()}
              </Text>
              {error && enabled === null ? (
                <Pressable onPress={load} accessibilityRole="button" style={styles.retryBtn}>
                  <Text style={[styles.retryText, { color: theme.tokens.accent.base }]}>
                    {m.native_retry()}
                  </Text>
                </Pressable>
              ) : null}
            </View>
            {enabled === null ? (
              error ? null : <ActivityIndicator size="small" color={c.muted} accessibilityLabel={m.native_server_loading()} />
            ) : (
              <Switch
                value={enabled}
                disabled={saving}
                accessibilityLabel={m.native_settings_coordination_beta()}
                onValueChange={toggle}
              />
            )}
          </View>
        </View>
      )}
      <View style={[styles.card, { backgroundColor: superficie(theme, 0.6), borderColor: c.border }]}>
        <View style={styles.row}>
          <View style={styles.textWrap}>
            <Text style={[styles.label, { color: c.text }]}>{m.mobile_beta_hide_children()}</Text>
            <Text
              style={[styles.hint, { color: hideError ? theme.tokens.status.error : c.muted }]}
              accessibilityRole={hideError ? 'alert' : undefined}
            >
              {hideError ?? m.mobile_beta_hide_children_hint()}
            </Text>
          </View>
          <Switch
            value={hideChildren}
            accessibilityLabel={m.mobile_beta_hide_children()}
            onValueChange={(next) => {
              haptic.selection();
              setHideError(null);
              void chooseHideChildren(next, server?.id).catch((err) => {
                setHideError(err instanceof Error ? err.message : String(err));
                haptic.error();
              });
            }}
          />
        </View>
      </View>
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  lead: {
    ...theme.type.meta,
    paddingHorizontal: theme.base.space[1],
  },
  card: {
    borderRadius: theme.base.radius.lg,
    borderWidth: 1,
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3],
  },
  row: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: theme.base.space[3],
  },
  textWrap: {
    flex: 1,
    gap: theme.base.space[1],
  },
  label: {
    ...theme.type.control,
  },
  hint: {
    ...theme.type.meta,
  },
  retryBtn: {
    minHeight: 44,
    justifyContent: 'center',
    alignSelf: 'flex-start',
  },
  retryText: {
    ...theme.type.meta,
    fontWeight: theme.base.weight.semibold,
  },
}));
