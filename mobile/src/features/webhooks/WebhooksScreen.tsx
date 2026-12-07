import { useCallback, useEffect, useState } from 'react';
import { ActivityIndicator, Alert, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import * as Clipboard from 'expo-clipboard';
import {
  buildWebhookCurl,
  clearWebhookRequests,
  createWebhook,
  deleteWebhook,
  listWebhookRequests,
  listWebhooks,
  pauseWebhook,
  replayWebhookRequest,
  resumeWebhook,
  rotateWebhook,
  type CapturedWebhookRequest,
  type WebhookBridge,
  type WebhooksStatus,
} from '@hangar/core';
import { Pagina } from '../config/Pagina';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { INK } from '../../theme/scale';
import * as m from '@hangar/core/src/paraglide/messages';
import { WebhookCard, WebhookRequestRow } from './WebhooksPieces';

type ScreenMode =
  | { kind: 'list' }
  | { kind: 'inspector'; bridge: WebhookBridge }
  | { kind: 'detail'; bridge: WebhookBridge; req: CapturedWebhookRequest };

const errText = (e: unknown) => (e instanceof Error ? e.message.replace(/^\d{3}: /, '') : String(e));

export default function WebhooksScreen() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const server = useServers((s) => s.active());

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<WebhooksStatus | null>(null);
  const [webhooks, setWebhooks] = useState<WebhookBridge[]>([]);
  const [mode, setMode] = useState<ScreenMode>({ kind: 'list' });
  const [showCreate, setShowCreate] = useState(false);
  const [name, setName] = useState('');
  const [port, setPort] = useState('3000');
  const [targetPath, setTargetPath] = useState('');
  const [busy, setBusy] = useState(false);

  const [requests, setRequests] = useState<CapturedWebhookRequest[]>([]);
  const [reqLoading, setReqLoading] = useState(false);
  const [detailTab, setDetailTab] = useState<'req' | 'res' | 'curl'>('req');
  const [replaying, setReplaying] = useState(false);

  const load = useCallback(async () => {
    if (!server) {
      setLoading(false);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const res = await listWebhooks(server);
      setStatus(res.status);
      setWebhooks(res.webhooks);
    } catch (e) {
      setError(errText(e));
    } finally {
      setLoading(false);
    }
  }, [server]);

  useEffect(() => {
    void load();
  }, [load]);

  const openInspector = useCallback(async (bridge: WebhookBridge) => {
    if (!server) return;
    setMode({ kind: 'inspector', bridge });
    setReqLoading(true);
    try {
      const res = await listWebhookRequests(server, bridge.id, 50);
      setRequests(res.requests);
    } catch (e) {
      toast.erro(errText(e));
    } finally {
      setReqLoading(false);
    }
  }, [server]);

  const copyUrl = async (url: string) => {
    await Clipboard.setStringAsync(url);
    haptic.selection();
    toast.ok(m.webhooks_copied());
  };

  const handleCreate = async () => {
    if (!server || busy) return;
    const p = Number.parseInt(port.trim(), 10);
    if (!name.trim() || !Number.isFinite(p) || p < 1 || p > 65535) {
      toast.erro(m.webhooks_invalid_input());
      return;
    }
    setBusy(true);
    try {
      const res = await createWebhook(server, {
        name: name.trim(),
        port: p,
        target_path: targetPath.trim(),
        scope: 'machine',
      });
      setStatus(res.status);
      setWebhooks((prev) => [...prev, res.webhook]);
      setName('');
      setTargetPath('');
      setShowCreate(false);
      haptic.success();
    } catch (e) {
      haptic.error();
      toast.erro(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const handleTogglePause = async (bridge: WebhookBridge) => {
    if (!server || busy) return;
    setBusy(true);
    try {
      const { webhook } = bridge.paused ? await resumeWebhook(server, bridge.id) : await pauseWebhook(server, bridge.id);
      setWebhooks((prev) => prev.map((w) => (w.id === webhook.id ? webhook : w)));
      setMode((prev) => (prev.kind !== 'list' && prev.bridge.id === webhook.id ? { ...prev, bridge: webhook } : prev));
      haptic.selection();
    } catch (e) {
      toast.erro(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const handleRotate = async (bridge: WebhookBridge) => {
    if (!server || busy) return;
    setBusy(true);
    try {
      const { webhook } = await rotateWebhook(server, bridge.id);
      setWebhooks((prev) => prev.map((w) => (w.id === webhook.id ? webhook : w)));
      toast.ok(m.webhooks_rotated());
      haptic.success();
    } catch (e) {
      toast.erro(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = (bridge: WebhookBridge) => {
    if (!server || busy) return;
    Alert.alert(m.webhooks_delete_confirm_title(), m.webhooks_delete_confirm_body(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      {
        text: m.webhooks_delete(),
        style: 'destructive',
        onPress: () => {
          void (async () => {
            setBusy(true);
            try {
              await deleteWebhook(server, bridge.id);
              setWebhooks((prev) => prev.filter((w) => w.id !== bridge.id));
              setMode((prev) => (prev.kind !== 'list' && prev.bridge.id === bridge.id ? { kind: 'list' } : prev));
              haptic.success();
            } catch (e) {
              toast.erro(errText(e));
            } finally {
              setBusy(false);
            }
          })();
        },
      },
    ]);
  };

  const handleReplay = async (bridge: WebhookBridge, req: CapturedWebhookRequest) => {
    if (!server || replaying) return;
    setReplaying(true);
    try {
      const { request } = await replayWebhookRequest(server, bridge.id, req.id);
      setRequests((prev) => [request, ...prev].slice(0, 50));
      setMode({ kind: 'detail', bridge, req: request });
      haptic.success();
      toast.ok(m.webhooks_inspector_replayed());
    } catch (e) {
      haptic.error();
      toast.erro(errText(e));
    } finally {
      setReplaying(false);
    }
  };

  if (mode.kind === 'detail') {
    const { bridge, req } = mode;
    const curl = buildWebhookCurl(req);
    return (
      <Pagina>
        <View style={styles.topRow}>
          <Pressable onPress={() => setMode({ kind: 'inspector', bridge })} style={styles.linkBtn}>
            <Text style={[styles.linkText, { color: theme.tokens.accent.base }]}>← {bridge.name}</Text>
          </Pressable>
          <Pressable
            onPress={() => void handleReplay(bridge, req)}
            disabled={replaying}
            style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }]}
          >
            <Text style={[styles.primaryBtnText, { color: INK.onAccent }]}>
              {replaying ? m.webhooks_inspector_replaying() : m.webhooks_inspector_replay()}
            </Text>
          </Pressable>
        </View>

        <SectionCard title={`${req.method} ${req.subpath} · ${req.status ?? '---'}`}>
          <Text style={[styles.mono, { color: c.muted }]}>{req.target_url}</Text>
          <Text style={[styles.meta, { color: c.faint }]}>{req.id} · {req.duration_ms} ms · {req.request_size} B</Text>
          <View style={styles.tabs}>
            {(['req', 'res', 'curl'] as const).map((t) => (
              <Pressable
                key={t}
                onPress={() => setDetailTab(t)}
                style={[styles.tabBtn, detailTab === t && { backgroundColor: theme.tokens.accent.base }]}
              >
                <Text style={[styles.tabText, { color: detailTab === t ? INK.onAccent : c.text }]}>
                  {t === 'req' ? m.webhooks_inspector_tab_req() : t === 'res' ? m.webhooks_inspector_tab_res() : m.webhooks_inspector_tab_curl()}
                </Text>
              </Pressable>
            ))}
          </View>
          {detailTab === 'curl' ? (
            <View style={styles.stackGap}>
              <Pressable
                onPress={() => {
                  void Clipboard.setStringAsync(curl);
                  toast.ok(m.webhooks_inspector_curl_copied());
                }}
                style={[styles.outlineBtn, { borderColor: c.border }]}
              >
                <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.webhooks_inspector_copy_curl()}</Text>
              </Pressable>
              <Text selectable style={[styles.code, { backgroundColor: c.inset, color: c.text }]}>{curl}</Text>
            </View>
          ) : (
            <View style={styles.stackGap}>
              <Text style={[styles.label, { color: c.muted }]}>{m.webhooks_inspector_headers()}</Text>
              {(detailTab === 'req' ? req.request_headers : req.response_headers).map(([k, v], idx) => (
                <Text key={`${k}-${idx}`} style={[styles.mono, { color: c.text }]}>{k}: {v}</Text>
              ))}
              <Text style={[styles.label, { color: c.muted }]}>{m.webhooks_inspector_body()}</Text>
              <Text selectable style={[styles.code, { backgroundColor: c.inset, color: c.text }]}>
                {(detailTab === 'req' ? req.request_body : req.response_body) || m.webhooks_inspector_body_empty()}
              </Text>
            </View>
          )}
        </SectionCard>
      </Pagina>
    );
  }

  if (mode.kind === 'inspector') {
    const { bridge } = mode;
    return (
      <Pagina>
        <View style={styles.topRow}>
          <Pressable onPress={() => setMode({ kind: 'list' })} style={styles.linkBtn}>
            <Text style={[styles.linkText, { color: theme.tokens.accent.base }]}>← {m.webhooks_back_list()}</Text>
          </Pressable>
          <View style={styles.rowGap}>
            <Pressable onPress={() => void openInspector(bridge)} style={[styles.outlineBtn, { borderColor: c.border }]}>
              <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.webhooks_refresh()}</Text>
            </Pressable>
            <Pressable
              onPress={() => {
                if (!server) return;
                void clearWebhookRequests(server, bridge.id)
                  .then(() => setRequests([]))
                  .catch((e) => toast.erro(errText(e)));
              }}
              style={[styles.outlineBtn, { borderColor: c.border }]}
            >
              <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.webhooks_inspector_clear()}</Text>
            </Pressable>
            <Pressable
              disabled={busy}
              onPress={() => void handleTogglePause(bridge)}
              style={[styles.outlineBtn, { borderColor: c.border }]}
            >
              <Text style={[styles.outlineBtnText, { color: c.text }]}>{bridge.paused ? m.webhooks_resume() : m.webhooks_pause()}</Text>
            </Pressable>
            <Pressable disabled={busy} onPress={() => handleDelete(bridge)} style={[styles.outlineBtn, { borderColor: c.border }]}>
              <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.webhooks_delete()}</Text>
            </Pressable>
          </View>
        </View>

        <SectionCard title={`${bridge.name} · :${bridge.port}${bridge.target_path}`}>
          {reqLoading ? (
            <ActivityIndicator color={c.muted} />
          ) : requests.length === 0 ? (
            <Text style={[styles.bodyMuted, { color: c.muted }]}>{m.webhooks_inspector_empty()}</Text>
          ) : (
            requests.map((r) => (
              <WebhookRequestRow
                key={r.id}
                method={r.method}
                subpath={r.subpath}
                status={r.status}
                durationMs={r.duration_ms}
                isReplay={r.is_replay}
                onPress={() => {
                  setDetailTab('req');
                  setMode({ kind: 'detail', bridge, req: r });
                }}
              />
            ))
          )}
        </SectionCard>
      </Pagina>
    );
  }

  const machineHooks = webhooks.filter((w) => w.scope === 'machine');
  const sessionHooks = webhooks.filter((w) => w.scope === 'session');

  return (
    <Pagina>
      <View style={styles.topRow}>
        <Text style={[styles.subtitle, { color: c.muted }]}>{m.webhooks_subtitle()}</Text>
        <Pressable
          onPress={() => setShowCreate((v) => !v)}
          style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }]}
        >
          <Text style={[styles.primaryBtnText, { color: INK.onAccent }]}>+ {m.webhooks_new()}</Text>
        </Pressable>
      </View>

      {showCreate ? (
        <SectionCard title={m.webhooks_new()}>
          <TextInput
            value={name}
            onChangeText={setName}
            placeholder={m.webhooks_field_name_ph()}
            placeholderTextColor={c.faint}
            style={[styles.input, { borderColor: c.border, backgroundColor: c.inset, color: c.text }]}
          />
          <TextInput
            value={port}
            onChangeText={setPort}
            keyboardType="number-pad"
            placeholder={m.webhooks_field_port()}
            placeholderTextColor={c.faint}
            style={[styles.input, { borderColor: c.border, backgroundColor: c.inset, color: c.text }]}
          />
          <TextInput
            value={targetPath}
            onChangeText={setTargetPath}
            autoCapitalize="none"
            autoCorrect={false}
            placeholder={m.webhooks_field_path_ph()}
            placeholderTextColor={c.faint}
            style={[styles.input, { borderColor: c.border, backgroundColor: c.inset, color: c.text }]}
          />
          <Pressable
            onPress={() => void handleCreate()}
            disabled={busy}
            style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, alignSelf: 'flex-start' }]}
          >
            <Text style={[styles.primaryBtnTextMd, { color: INK.onAccent }]}>
              {busy ? m.webhooks_creating() : m.webhooks_create()}
            </Text>
          </Pressable>
        </SectionCard>
      ) : null}

      {loading ? (
        <ActivityIndicator color={c.muted} />
      ) : error ? (
        <SectionCard title={m.webhooks_title()}>
          <Text style={{ color: theme.tokens.status.error }}>{error}</Text>
        </SectionCard>
      ) : status && !status.connect_linked ? (
        <SectionCard title={m.webhooks_connect_off_title()}>
          <Text style={[styles.bodyMuted, { color: c.muted }]}>{m.webhooks_connect_off_body()}</Text>
          <Pressable
            onPress={() => router.push('/connect' as never)}
            style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, alignSelf: 'flex-start' }]}
          >
            <Text style={[styles.primaryBtnTextMd, { color: INK.onAccent }]}>{m.webhooks_open_connect()}</Text>
          </Pressable>
        </SectionCard>
      ) : (
        <>
          {status?.hook_host ? (
            <SectionCard title={m.webhooks_status_ready()}>
              <Text style={[styles.mono, { color: c.text }]}>https://{status.hook_host}</Text>
              {!status.hook_published ? (
                <Text style={[styles.outlineBtnText, { color: c.muted }]}>{m.webhooks_status_first()}</Text>
              ) : null}
            </SectionCard>
          ) : null}

          <SectionCard title={m.webhooks_section_machine()}>
            {machineHooks.length === 0 ? (
              <Text style={[styles.bodyMuted, { color: c.muted }]}>{m.webhooks_empty_machine()}</Text>
            ) : (
              machineHooks.map((w) => (
                <View key={w.id} style={styles.bridgeWrap}>
                  <WebhookCard
                    name={w.name}
                    target={`127.0.0.1:${w.port}${w.target_path}`}
                    url={w.url ?? `/${w.token}`}
                    paused={w.paused}
                    requestCount={w.request_count}
                    lastStatus={w.last_status}
                    onCopy={() => void copyUrl(w.url ?? `/${w.token}`)}
                    onInspect={() => void openInspector(w)}
                  />
                  <View style={styles.rowGap}>
                    <Pressable disabled={busy} onPress={() => void handleTogglePause(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: c.text }]}>{w.paused ? m.webhooks_resume() : m.webhooks_pause()}</Text>
                    </Pressable>
                    <Pressable disabled={busy} onPress={() => void handleRotate(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.webhooks_rotate()}</Text>
                    </Pressable>
                    <Pressable disabled={busy} onPress={() => handleDelete(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.webhooks_delete()}</Text>
                    </Pressable>
                  </View>
                </View>
              ))
            )}
          </SectionCard>

          <SectionCard title={m.webhooks_section_session()}>
            {sessionHooks.length === 0 ? (
              <Text style={[styles.bodyMuted, { color: c.muted }]}>{m.webhooks_empty_session()}</Text>
            ) : (
              sessionHooks.map((w) => (
                <View key={w.id} style={styles.bridgeWrap}>
                  <WebhookCard
                    name={w.name}
                    target={`127.0.0.1:${w.port}${w.target_path}`}
                    url={w.url ?? `/${w.token}`}
                    paused={w.paused}
                    requestCount={w.request_count}
                    lastStatus={w.last_status}
                    sessionName={w.session_name}
                    onCopy={() => void copyUrl(w.url ?? `/${w.token}`)}
                    onInspect={() => void openInspector(w)}
                  />
                  <View style={styles.rowGap}>
                    <Pressable disabled={busy} onPress={() => void handleTogglePause(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: c.text }]}>{w.paused ? m.webhooks_resume() : m.webhooks_pause()}</Text>
                    </Pressable>
                    <Pressable disabled={busy} onPress={() => void handleRotate(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.webhooks_rotate()}</Text>
                    </Pressable>
                    <Pressable disabled={busy} onPress={() => handleDelete(w)} style={[styles.outlineBtn, { borderColor: c.border }]}>
                      <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.webhooks_delete()}</Text>
                    </Pressable>
                  </View>
                </View>
              ))
            )}
          </SectionCard>
        </>
      )}
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  topRow: { flexDirection: 'row', flexWrap: 'wrap', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  subtitle: { flex: 1, fontSize: theme.base.text.xs },
  rowGap: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  stackGap: { gap: theme.base.space[2] },
  bridgeWrap: { gap: theme.base.space[1.5] },
  linkBtn: { paddingVertical: theme.base.space[1.5] },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  primaryBtn: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderRadius: theme.base.radius.sm },
  primaryBtnText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  primaryBtnTextMd: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  outlineBtn: {
    borderWidth: 1,
    minHeight: 44,
    minWidth: 44,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[1.5],
    borderRadius: theme.base.radius.sm,
  },
  outlineBtnText: { fontSize: theme.base.text.xxs },
  bodyMuted: { fontSize: theme.base.text.xs },
  input: { borderWidth: 1, borderRadius: theme.base.radius.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], fontSize: theme.base.text.xs },
  mono: { fontSize: theme.base.text.xxs, fontFamily: theme.base.fontMono },
  meta: { fontSize: theme.base.text.xxxs },
  label: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  code: { padding: theme.base.space[3], borderRadius: theme.base.radius.sm, fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs },
  tabs: { flexDirection: 'row', gap: theme.base.space[1.5], marginVertical: theme.base.space[1] },
  tabBtn: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5], borderRadius: theme.base.radius.sm },
  tabText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
}));
