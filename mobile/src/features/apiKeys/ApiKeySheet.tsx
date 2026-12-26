import { useEffect, useRef, useState } from 'react';
import { Alert } from 'react-native';
import {
  API_KEY_FEATURE_PROVIDERS,
  createApiKey,
  deleteApiKey,
  updateApiKey,
  type ApiKeyEntry,
  type ApiKeyFeature,
  type ApiKeyProvider,
  type ApiKeysSnapshot,
  type Server,
} from '@hangar/core';
import { MachineField, MachineGroup, MachineHelp, MachineRow } from '../machines/MachineRows';
import { MachineSheet, Notice } from '../machines/parts';
import { PickerRow } from '../dream/rows';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { ALL_PROVIDERS, defaultNameForProvider, featureLabel, providerLabel } from './labels';

const errMsg = (e: unknown, provider: ApiKeyProvider) => {
  if ((e as { code?: string } | null)?.code === 'api_key_rejected') return m.api_keys_rejected({ provider: providerLabel(provider) });
  return e instanceof Error && e.message ? e.message : m.erro_desconhecido();
};

export function ApiKeySheet({
  server,
  entry,
  existing,
  bindFeature,
  providers,
  onClose,
  onChanged,
}: {
  server: Server;
  entry: ApiKeyEntry | null;
  existing: ApiKeyEntry[];
  bindFeature?: ApiKeyFeature;
  /** Os que o servidor aceita para o recurso: o mais antigo não conhece os novos. */
  providers?: ApiKeyProvider[];
  onClose: () => void;
  onChanged: (snapshot: ApiKeysSnapshot) => void;
}) {
  const allowed = providers?.length ? providers : bindFeature ? API_KEY_FEATURE_PROVIDERS[bindFeature] : ALL_PROVIDERS;
  const [provider, setProvider] = useState<ApiKeyProvider>(entry?.provider ?? allowed[0]);
  const [name, setName] = useState(entry?.name ?? '');
  const [baseUrl, setBaseUrl] = useState(entry?.base_url ?? '');
  const [secret, setSecret] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const alive = useRef(true);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const defaultName = defaultNameForProvider(existing, provider);
  const isCustom = provider === 'custom';
  const validUrl = !isCustom || /^https?:\/\//i.test(baseUrl.trim());
  const canSave = !busy && validUrl && (entry ? !!name.trim() : !!secret.trim());

  const run = async (work: () => Promise<void>) => {
    if (!alive.current || busy) return;
    setBusy(true);
    setError('');
    try {
      await work();
    } catch (e) {
      if (!alive.current) return;
      setError(errMsg(e, provider));
      haptic.error();
    } finally {
      if (alive.current) setBusy(false);
    }
  };

  const save = () =>
    run(async () => {
      const snap = entry
        ? await updateApiKey(server, entry.id, {
            name: name.trim(),
            base_url: isCustom ? baseUrl.trim() : undefined,
            secret: secret.trim() || undefined,
          })
        : await createApiKey(server, {
            provider,
            name: name.trim() || defaultName,
            base_url: isCustom ? baseUrl.trim() : undefined,
            secret: secret.trim(),
            bind_feature: bindFeature,
          });
      toast.ok(
        bindFeature
          ? m.api_keys_bound_notice({ feature: featureLabel(bindFeature) })
          : m.api_keys_saved_notice(),
      );
      onChanged(snap);
      if (alive.current) onClose();
    });

  const confirmDelete = () => {
    if (!entry) return;
    const uses = entry.usages.map(featureLabel).join(', ');
    const body = uses
      ? m.api_keys_delete_in_use({ uses })
      : m.api_keys_delete_unused();
    Alert.alert(m.api_keys_delete_title(), body, [
      { text: m.comum_cancelar(), style: 'cancel' },
      {
        text: uses ? m.api_keys_delete_unbind_confirm() : m.api_keys_delete_confirm(),
        style: 'destructive',
        onPress: () =>
          void run(async () => {
            const snap = await deleteApiKey(server, entry.id);
            toast.ok(m.api_keys_deleted_notice());
            onChanged(snap);
            if (alive.current) onClose();
          }),
      },
    ]);
  };

  const title = entry
    ? m.api_keys_edit_title()
    : bindFeature
      ? m.api_keys_new_for({ feature: featureLabel(bindFeature) })
      : m.api_keys_new();

  const saveLabel = entry
    ? m.api_keys_save_changes()
    : bindFeature
      ? m.api_keys_save_and_bind()
      : m.api_keys_save();

  const usesText = entry && entry.usages.length ? entry.usages.map(featureLabel).join(', ') : '';

  return (
    <MachineSheet title={title} onClose={onClose}>
      {error ? <Notice text={error} error /> : null}
      <MachineGroup>
        {entry || allowed.length === 1 ? (
          <MachineRow title={m.api_keys_provider()} value={providerLabel(provider)} />
        ) : (
          <PickerRow
            title={m.api_keys_provider()}
            value={providerLabel(provider)}
            disabled={busy}
            options={allowed.map((p) => ({
              id: p,
              title: providerLabel(p),
              selected: p === provider,
            }))}
            onPick={(id) => setProvider(id as ApiKeyProvider)}
          />
        )}
        {isCustom ? (
          <MachineField
            label={m.api_keys_base_url()}
            value={baseUrl}
            onChangeText={setBaseUrl}
            placeholder={m.api_keys_base_url_placeholder()}
            autoCapitalize="none"
            autoCorrect={false}
            editable={!busy}
          />
        ) : null}
        <MachineField
          label={entry ? m.api_keys_secret_replace() : m.api_keys_secret()}
          value={secret}
          onChangeText={setSecret}
          placeholder={
            entry ? m.api_keys_secret_replace_placeholder() : m.api_keys_secret_placeholder()
          }
          secureTextEntry
          autoCapitalize="none"
          autoCorrect={false}
          editable={!busy}
        />
        <MachineField
          label={m.api_keys_name()}
          value={name}
          onChangeText={setName}
          placeholder={m.api_keys_name_optional({ name: defaultName })}
          editable={!busy}
        />
      </MachineGroup>
      <MachineHelp>
        {entry ? m.api_keys_name_rename_hint() : m.api_keys_secret_hint()}
      </MachineHelp>
      {usesText ? <Notice text={m.api_keys_rotate_notice({ uses: usesText })} /> : null}
      <MachineGroup>
        <MachineRow title={saveLabel} action disabled={!canSave} onPress={() => void save()} />
      </MachineGroup>
      {entry ? (
        <MachineGroup>
          <MachineRow
            title={m.api_keys_delete_confirm()}
            danger
            disabled={busy}
            onPress={confirmDelete}
          />
        </MachineGroup>
      ) : null}
    </MachineSheet>
  );
}
