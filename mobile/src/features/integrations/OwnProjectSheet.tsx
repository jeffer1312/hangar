import { useState } from 'react';
import { Linking, Pressable, Text, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  createIntegration,
  suggestIntegrationId,
  youtubeThumbnailUrl,
  type CreateIntegrationInput,
  type IntegrationPreset,
  type IntegrationView,
  type Server,
} from '@hangar/core';
import { usePalette } from '../assistant/AssistantPageParts';
import { MachineField, MachineGroup, MachineRow } from '../machines/MachineRows';
import { MachineSheet, Notice } from '../machines/parts';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import { integrationErrorText } from './errors';
import { IntegrationIcon } from './IntegrationIcon';
import { ActionButton, StepRow } from './IntegrationPageParts';
import * as m from '@hangar/core/src/paraglide/messages';

/**
 * Google pelo projeto próprio: vídeo, passos, Client ID e Secret (ou os já salvos) e os serviços a criar. Cria cada um
 * pelo mesmo corpo do formulário do preset; o login começa pelo primeiro e os outros ficam esperando login na lista.
 */
export function OwnProjectSheet({ server, presets, existingIntegrations, onClose, onCreated }: {
  server: Server;
  /** Os de projeto próprio servidos, na ordem Gmail, Drive, Agenda. */
  presets: IntegrationPreset[];
  existingIntegrations: readonly IntegrationView[];
  onClose: () => void;
  /** `complete`: todos os marcados foram criados e a folha pode fechar. */
  onCreated: (created: IntegrationView[], complete: boolean) => void;
}) {
  const p = usePalette();
  const { theme } = useUnistyles();
  const guide = presets.find((preset) => preset.setup_guide)?.setup_guide ?? null;
  // Link vindo do servidor (pode ser outra máquina): só página https.
  const videoUrl = guide?.video_url && /^https:\/\//i.test(guide.video_url) ? guide.video_url : null;
  const thumb = youtubeThumbnailUrl(videoUrl);
  const redirectUri = guide?.redirect_uri ?? null;
  const reusable = existingIntegrations.filter((item) => item.can_reuse_google_credentials === true);
  const [picked, setPicked] = useState<Set<string>>(() => new Set(presets.map((preset) => preset.id)));
  const [clientId, setClientId] = useState('');
  const [clientSecret, setClientSecret] = useState('');
  const [reuseFrom, setReuseFrom] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [thumbFailed, setThumbFailed] = useState(false);

  const openVideo = () => {
    if (videoUrl) Linking.openURL(videoUrl).catch(() => toast.erro(m.integrations_open_failed()));
  };

  const toggle = (id: string) => {
    haptic.selection();
    setError('');
    setPicked((cur) => {
      const next = new Set(cur);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const submit = async () => {
    if (busy) return;
    const chosen = presets.filter((preset) => picked.has(preset.id));
    if (chosen.length === 0) { setError(m.integrations_choose_service()); haptic.error(); return; }
    if (!reuseFrom && !clientId.trim()) { setError(m.integrations_validation_client_id()); haptic.error(); return; }
    setBusy(true);
    setError('');
    const used = new Set(existingIntegrations.map((item) => item.id));
    const created: IntegrationView[] = [];
    try {
      for (const preset of chosen) {
        const id = suggestIntegrationId(preset.id, used);
        used.add(id);
        const body: CreateIntegrationInput = {
          id,
          name: preset.name,
          preset: preset.id,
          transport: { kind: 'remote_http', url: preset.url, header_names: [] },
          auth: { kind: 'oauth_manual_client', client_id: reuseFrom ? '' : clientId.trim(), scopes: preset.default_scopes },
          policy: 'read_free_ask_write',
          pinned: false,
          projects: [],
          ...(reuseFrom ? { reuse_google_credentials_from: reuseFrom } : {}),
          ...(!reuseFrom && clientSecret.trim() ? { secrets: { oauth_client_secret: clientSecret.trim() } } : {}),
        };
        created.push(await createIntegration(server, body));
      }
    } catch (e) {
      setError(integrationErrorText(e));
      haptic.error();
    } finally {
      setBusy(false);
    }
    if (created.length === 0) return;
    // O que já foi criado sai das marcadas: tentar de novo não cria a mesma conta duas vezes.
    setPicked((cur) => new Set([...cur].filter((id) => !created.some((item) => item.preset === id))));
    toast.ok(m.integrations_created());
    onCreated(created, created.length === chosen.length);
  };

  return (
    <MachineSheet title={m.integrations_own_title()} onClose={onClose}>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_own_body()}</Text>

      {videoUrl ? (
        <Pressable accessibilityRole="button" accessibilityLabel={`${m.integrations_own_video_caption()} · ${m.integrations_google_own_video_len()}`}
          onPress={openVideo} style={({ pressed }) => [styles.video, { borderColor: p.line, backgroundColor: p.canvas, opacity: pressed ? 0.85 : 1 }]}>
          {thumb && !thumbFailed ? (
            <Image source={{ uri: thumb }} style={styles.thumb} contentFit="cover" onError={() => setThumbFailed(true)} accessible={false} />
          ) : null}
          <View style={[styles.play, { backgroundColor: theme.ink.scrim }]}>
            <Icon name="Play" size={22} color={theme.ink.onAccent} />
          </View>
          <View style={[styles.caption, { backgroundColor: theme.ink.scrim }]}>
            <Text style={[styles.captionText, { color: theme.ink.onAccent }]} numberOfLines={1}>{m.integrations_own_video_caption()}</Text>
            <Text style={[styles.captionText, { color: theme.ink.onAccent }]}>{m.integrations_google_own_video_len()}</Text>
          </View>
        </Pressable>
      ) : null}

      <View style={styles.steps}>
        <StepRow n={1} title={m.integrations_own_step1()} />
        <StepRow n={2} title={m.integrations_own_step2()} />
        <StepRow n={3} title={m.integrations_own_step3()} />
      </View>

      {redirectUri ? (
        <MachineGroup>
          <MachineRow
            title={redirectUri}
            description={m.integrations_setup_redirect()}
            value={m.integrations_copy()}
            onPress={() => {
              Clipboard.setStringAsync(redirectUri)
                .then(() => toast.ok(m.integrations_copied()))
                .catch(() => toast.erro(m.integrations_copy_failed()));
            }}
          />
        </MachineGroup>
      ) : null}

      {reusable.length > 0 ? (
        <MachineGroup>
          <MachineRow title={m.integrations_google_credential_manual()} selected={reuseFrom === null} disabled={busy}
            onPress={() => { haptic.selection(); setReuseFrom(null); }} />
          {reusable.map((source) => (
            <MachineRow key={source.id} title={source.name} description={`${m.integrations_google_credential_source()} · ${source.id}`}
              accessibilityLabel={`${source.name} (${source.id})`} selected={reuseFrom === source.id} disabled={busy}
              onPress={() => { haptic.selection(); setReuseFrom(source.id); }} />
          ))}
        </MachineGroup>
      ) : null}

      {reuseFrom ? null : (
        <MachineGroup>
          <MachineField label={m.integrations_field_client_id()} value={clientId} editable={!busy} placeholder="123…apps.googleusercontent.com"
            onChangeText={(t) => { setError(''); setClientId(t); }} />
          <MachineField label={m.integrations_field_client_secret()} value={clientSecret} editable={!busy} secureTextEntry autoComplete="off"
            textContentType="none" placeholder="GOCSPX-…" onChangeText={setClientSecret} />
        </MachineGroup>
      )}

      <Text style={[styles.label, { color: p.ink }]}>{m.integrations_own_services()}</Text>
      <View style={styles.services}>
        {presets.map((preset) => {
          const on = picked.has(preset.id);
          return (
            <Pressable key={preset.id} accessibilityRole="checkbox" accessibilityLabel={preset.name} accessibilityState={{ checked: on, disabled: busy }}
              disabled={busy} onPress={() => toggle(preset.id)}
              style={({ pressed }) => [styles.service, { borderColor: on ? p.accA(0.55) : p.line2, backgroundColor: on ? p.accA(0.1) : pressed ? p.s3 : 'transparent' }]}>
              <IntegrationIcon brand={preset.brand} name={preset.name} />
              <Text style={[styles.serviceName, { color: p.ink }]} numberOfLines={1}>{preset.name}</Text>
              <View style={[styles.box, { borderColor: on ? p.acc : p.line2, backgroundColor: on ? p.acc : 'transparent' }]}>
                {on ? <Icon name="Check" size={13} color={p.onAcc} /> : null}
              </View>
            </Pressable>
          );
        })}
      </View>

      <Text style={[styles.note, { color: p.ter }]}>{m.integrations_own_secret_note()}</Text>
      <Notice text={error} error />
      <View style={styles.buttons}>
        <ActionButton label={m.integrations_cancel()} disabled={busy} onPress={onClose} />
        <ActionButton kind="primary" label={busy ? m.integrations_saving() : m.integrations_connect()} busy={busy} onPress={() => void submit()} />
      </View>
    </MachineSheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  body: { fontSize: theme.base.text.sm, lineHeight: 20, paddingHorizontal: theme.base.space[1] },
  video: { height: 180, borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden', alignItems: 'center', justifyContent: 'center' },
  thumb: { position: 'absolute', top: 0, left: 0, right: 0, bottom: 0 },
  play: { width: 52, height: 52, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  caption: { position: 'absolute', left: 0, right: 0, bottom: 0, flexDirection: 'row', justifyContent: 'space-between', gap: theme.base.space[2],
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  captionText: { ...theme.type.meta },
  steps: { gap: theme.base.space[3], paddingHorizontal: theme.base.space[1] },
  label: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[1] },
  services: { gap: theme.base.space[2] },
  service: { minHeight: 52, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2] },
  serviceName: { flex: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  box: { width: 22, height: 22, borderRadius: theme.base.radius.xs, borderWidth: 1.5, alignItems: 'center', justifyContent: 'center' },
  note: { ...theme.type.caption, paddingHorizontal: theme.base.space[1] },
  buttons: { flexDirection: 'row', justifyContent: 'flex-end', gap: theme.base.space[2] },
}));
