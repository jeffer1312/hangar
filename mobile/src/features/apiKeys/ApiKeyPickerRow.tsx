import { useCallback, useEffect, useRef, useState } from 'react';
import { useFocusEffect, useRouter } from 'expo-router';
import {
  API_KEY_FEATURE_PROVIDERS,
  bindApiKey,
  compatibleApiKeys,
  listApiKeys,
  type ApiKeyFeature,
  type ApiKeysSnapshot,
  type Server,
} from '@hangar/core';
import { PickerRow } from '../dream/rows';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { ApiKeySheet } from './ApiKeySheet';
import { entryOptionLabel, featureLabel, providerLabel } from './labels';

const NONE_ID = '__none__';
const NEW_ID = '__new__';
const MANAGE_ID = '__manage__';

export function ApiKeyPickerRow({
  server,
  feature,
  title,
  description,
  noneLabel,
  disabled,
  onChanged,
}: {
  server: Server | null | undefined;
  feature: ApiKeyFeature;
  title?: string;
  description?: string;
  noneLabel?: string;
  disabled?: boolean;
  onChanged?: () => void;
}) {
  const router = useRouter();
  const [snapshot, setSnapshot] = useState<ApiKeysSnapshot | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const [busy, setBusy] = useState(false);
  const [creating, setCreating] = useState(false);
  const seq = useRef(0);

  const load = useCallback(() => {
    if (!server) return;
    const id = ++seq.current;
    setUnsupported(false);
    listApiKeys(server)
      .then((next) => {
        if (id === seq.current) setSnapshot(next);
      })
      .catch((e: unknown) => {
        if (id !== seq.current) return;
        if ((e as { status?: number })?.status === 404) setUnsupported(true);
      });
  }, [server?.id, server?.baseUrl, server?.token]);

  useEffect(() => {
    setSnapshot(null);
    return () => {
      seq.current++;
    };
  }, [server?.id, server?.baseUrl, server?.token]);

  useFocusEffect(
    useCallback(() => {
      load();
      return () => {
        seq.current++;
      };
    }, [load]),
  );

  if (!server || unsupported) return null;

  const allowed = snapshot?.compatibility?.[feature] ?? API_KEY_FEATURE_PROVIDERS[feature];
  const compat = compatibleApiKeys(snapshot, feature);
  const currentId = snapshot?.bindings?.[feature] ?? null;
  const current = currentId ? compat.find((k) => k.id === currentId) : undefined;
  const multi = allowed.length > 1;
  const noneText = noneLabel ?? m.api_keys_select_none();
  const addText =
    allowed.length === 1
      ? m.api_keys_add_provider_inline({ provider: providerLabel(allowed[0]) })
      : m.api_keys_add_inline();

  const onPick = (picked: string) => {
    if (picked === NEW_ID) {
      setCreating(true);
      return;
    }
    if (picked === MANAGE_ID) {
      router.push('/config/api-keys' as never);
      return;
    }
    const targetId = picked === NONE_ID ? null : picked;
    const reqId = ++seq.current;
    setBusy(true);
    bindApiKey(server, feature, targetId)
      .then((next) => {
        if (reqId !== seq.current) return;
        setSnapshot(next);
        toast.ok(
          targetId
            ? m.api_keys_bound_notice({ feature: featureLabel(feature) })
            : m.api_keys_unbound_notice({ feature: featureLabel(feature) }),
        );
        onChanged?.();
      })
      .catch((e: unknown) => {
        if (reqId !== seq.current) return;
        toast.erro(e instanceof Error && e.message ? e.message : m.erro_desconhecido());
        haptic.error();
      })
      .finally(() => {
        if (reqId === seq.current) setBusy(false);
      });
  };

  return (
    <>
      <PickerRow
        title={title ?? m.api_keys_select_label()}
        description={description ?? m.api_keys_select_hint()}
        value={current ? entryOptionLabel(current, multi) : noneText}
        disabled={disabled || busy || !snapshot}
        options={[
          { id: NONE_ID, title: noneText, selected: !current },
          ...compat.map((k) => ({
            id: k.id,
            title: entryOptionLabel(k, multi),
            selected: k.id === current?.id,
          })),
          { id: NEW_ID, title: addText, selected: false },
          { id: MANAGE_ID, title: m.api_keys_select_manage(), selected: false },
        ]}
        onPick={onPick}
      />
      {creating ? (
        <ApiKeySheet
          server={server}
          entry={null}
          existing={snapshot?.keys ?? []}
          bindFeature={feature}
          onClose={() => setCreating(false)}
          onChanged={(next) => {
            setSnapshot(next);
            onChanged?.();
          }}
        />
      ) : null}
    </>
  );
}
