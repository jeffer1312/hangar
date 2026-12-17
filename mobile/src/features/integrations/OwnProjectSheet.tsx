import { useRef, useState } from 'react';
import { Linking, Pressable, Text, View } from 'react-native';
import * as Clipboard from 'expo-clipboard';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  createIntegration,
  listIntegrations,
  presetIntegrationInput,
  suggestIntegrationId,
  youtubeThumbnailUrl,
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
  const [picked, setPicked] = useState<Set<string>>(() => new Set(presets.map((preset) => preset.id)));
  // O guia do servidor é o do primeiro marcado; sem nenhum marcado, o primeiro que tiver guia.
  const guide = (presets.find((preset) => picked.has(preset.id) && preset.setup_guide)
    ?? presets.find((preset) => preset.setup_guide))?.setup_guide ?? null;
  // Links vindos do servidor (pode ser outra máquina): só página https.
  const videoUrl = guide?.video_url && /^https:\/\//i.test(guide.video_url) ? guide.video_url : null;
  const docsUrl = guide?.docs_url && /^https:\/\//i.test(guide.docs_url) ? guide.docs_url : null;
  const thumb = youtubeThumbnailUrl(videoUrl);
  const videoLen = guide?.video_minutes ? m.integrations_google_own_video_len({ n: guide.video_minutes }) : null;
  const redirectUri = guide?.redirect_uri ?? null;
  const reusable = existingIntegrations.filter((item) => item.can_reuse_google_credentials === true);
  const [clientId, setClientId] = useState('');
  const [clientSecret, setClientSecret] = useState('');
  const [reuseFrom, setReuseFrom] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [thumbFailed, setThumbFailed] = useState(false);
  const [openedWith] = useState(() => new Set(existingIntegrations.map((item) => item.id)));
  // Lote que falhou no meio: a criação que deu erro pode ter entrado no servidor sem a resposta chegar.
  const partialRef = useRef(false);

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
    const created: IntegrationView[] = [];
    try {
      let known = existingIntegrations;
      if (partialRef.current) {
        // Relê antes de tentar de novo: o serviço que ganhou integração depois que a folha abriu já foi criado.
        known = await listIntegrations(server);
        for (const preset of chosen) {
          const arrived = known.find((item) => item.preset === preset.id && !openedWith.has(item.id));
          if (arrived) created.push(arrived);
        }
      }
      const used = new Set(known.map((item) => item.id));
      for (const preset of chosen) {
        if (created.some((item) => item.preset === preset.id)) continue;
        const id = suggestIntegrationId(preset.id, used);
        used.add(id);
        const body = presetIntegrationInput(preset, id, reuseFrom ? { reuseFrom } : { clientId, clientSecret });
        created.push(await createIntegration(server, body));
      }
    } catch (e) {
      setError(integrationErrorText(e));
      haptic.error();
    } finally {
      setBusy(false);
    }
    partialRef.current = created.length < chosen.length;
    if (created.length === 0) return;
    // O que já foi criado sai das marcadas: tentar de novo não cria a mesma conta duas vezes.
    setPicked((cur) => new Set([...cur].filter((id) => !created.some((item) => item.preset === id))));
    const complete = created.length === chosen.length;
    // Falha no meio: o erro fica na folha e o aviso diz quantas entraram.
    if (complete) toast.ok(m.integrations_created());
    else toast.aviso(m.integrations_created_partial({ created: created.length, total: chosen.length }));
    onCreated(created, complete);
  };

  return (
    <MachineSheet title={m.integrations_own_title()} onClose={onClose}>
      <Text style={[styles.body, { color: p.sub }]}>{m.integrations_own_body()}</Text>

      {videoUrl ? (
        <Pressable accessibilityRole="button" accessibilityLabel={videoLen ? `${m.integrations_own_video_caption()} · ${videoLen}` : m.integrations_own_video_caption()}
          onPress={openVideo} style={({ pressed }) => [styles.video, { borderColor: p.line, backgroundColor: p.canvas, opacity: pressed ? 0.85 : 1 }]}>
          {thumb && !thumbFailed ? (
            <Image source={{ uri: thumb }} style={styles.thumb} contentFit="cover" onError={() => setThumbFailed(true)} accessible={false} />
          ) : null}
          <View style={[styles.play, { backgroundColor: theme.ink.scrim }]}>
            <Icon name="Play" size={22} color={theme.ink.onAccent} />
          </View>
          <View style={[styles.caption, { backgroundColor: theme.ink.scrim }]}>
            <Text style={[styles.captionText, { color: theme.ink.onAccent }]} numberOfLines={1}>{m.integrations_own_video_caption()}</Text>
            {videoLen ? <Text style={[styles.captionText, { color: theme.ink.onAccent }]}>{videoLen}</Text> : null}
          </View>
        </Pressable>
      ) : null}

      {guide ? (
        <>
          <Text style={[styles.label, { color: p.ink }]} accessibilityRole="header">{guide.title}</Text>
          {guide.docs_hint ? <Text style={[styles.body, { color: p.sub }]}>{guide.docs_hint}</Text> : null}
          <View style={styles.steps}>
            {guide.steps.map((step, idx) => <StepRow key={idx} n={idx + 1} title={step} />)}
          </View>
        </>
      ) : (
        <View style={styles.steps}>
          {[m.integrations_own_step1(), m.integrations_own_step2(), m.integrations_own_step3()].map((step, idx) => <StepRow key={idx} n={idx + 1} title={step} />)}
        </View>
      )}

      {redirectUri || docsUrl ? (
        <MachineGroup>
          {docsUrl ? (
            <MachineRow title={m.integrations_setup_open_docs()} action
              onPress={() => { Linking.openURL(docsUrl).catch(() => toast.erro(m.integrations_open_failed())); }} />
          ) : null}
          {redirectUri ? <MachineRow
            title={redirectUri}
            description={m.integrations_setup_redirect()}
            value={m.integrations_copy()}
            onPress={() => {
              Clipboard.setStringAsync(redirectUri)
                .then(() => toast.ok(m.integrations_copied()))
                .catch(() => toast.erro(m.integrations_copy_failed()));
            }}
          /> : null}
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
          <MachineField label={m.integrations_field_client_id()} value={clientId} editable={!busy} placeholder={m.integrations_field_client_id_placeholder()}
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
