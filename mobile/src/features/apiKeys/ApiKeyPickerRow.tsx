import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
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
import { MachineRow } from '../machines/MachineRows';
import { Notice } from '../machines/parts';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { ApiKeySheet } from './ApiKeySheet';
import { entryOptionLabel, featureLabel, providerLabel } from './labels';

const NONE_ID = '__none__';
const EMPTY_ID = '__empty__';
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
  onBoundChange,
  onBusyChange,
  onReturnFocus,
  page,
  leading,
}: {
  server: Server | null | undefined;
  feature: ApiKeyFeature;
  title?: string;
  description?: string;
  noneLabel?: string;
  disabled?: boolean;
  onChanged?: () => void;
  onBoundChange?: (bound: boolean) => void;
  onBusyChange?: (busy: boolean) => void;
  onReturnFocus?: () => void;
  /** Desenho das linhas da página Memória (ver `PickerRow`). */
  page?: boolean;
  leading?: ReactNode;
}) {
  const router = useRouter();
  const [snapshot, setSnapshot] = useState<ApiKeysSnapshot | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState('');
  const [unsupported, setUnsupported] = useState(false);
  const [busy, setBusy] = useState(false);
  const [creating, setCreating] = useState<{ openedGen: number } | null>(null);
  const seq = useRef(0);
  const serverGen = useRef(0);
  const lastBoundRef = useRef<boolean | null>(null);
  const reportedBusyRef = useRef(false);
  const mountedOnce = useRef(false);
  const focusedRef = useRef(false);
  const serverRef = useRef(server);
  serverRef.current = server;

  // Refs evitam que callbacks recriados a cada render disparem loops em useEffect/useFocusEffect.
  const onBoundChangeRef = useRef(onBoundChange);
  onBoundChangeRef.current = onBoundChange;
  const onBusyChangeRef = useRef(onBusyChange);
  onBusyChangeRef.current = onBusyChange;
  const onReturnFocusRef = useRef(onReturnFocus);
  onReturnFocusRef.current = onReturnFocus;

  const reportBusy = useCallback((next: boolean) => {
    setBusy(next);
    if (reportedBusyRef.current !== next) {
      reportedBusyRef.current = next;
      onBusyChangeRef.current?.(next);
    }
  }, []);

  const reportBound = useCallback(
    (snap: ApiKeysSnapshot | null) => {
      const bound = Boolean(snap?.bindings?.[feature]);
      if (lastBoundRef.current !== bound) {
        lastBoundRef.current = bound;
        onBoundChangeRef.current?.(bound);
      }
    },
    [feature],
  );

  const load = useCallback(() => {
    const target = serverRef.current;
    if (!target) {
      setLoading(false);
      setLoadError('');
      return;
    }
    const id = ++seq.current;
    setUnsupported(false);
    setLoading(true);
    setLoadError('');
    listApiKeys(target)
      .then((next) => {
        if (id !== seq.current) return;
        setSnapshot(next);
        reportBound(next);
      })
      .catch((e: unknown) => {
        if (id !== seq.current) return;
        if ((e as { status?: number })?.status === 404) {
          setUnsupported(true);
          reportBound(null);
          return;
        }
        setLoadError(e instanceof Error && e.message ? e.message : m.api_keys_error_load());
      })
      .finally(() => {
        if (id === seq.current) setLoading(false);
      });
  }, [reportBound]);

  useEffect(() => {
    serverGen.current++;
    setSnapshot(null);
    setLoadError('');
    setCreating(null);
    reportBound(null);
    // Se o servidor mudar enquanto a tela já está focada (ex.: troca da máquina do Sonho), recarrega imediatamente.
    if (focusedRef.current) {
      load();
    }
    return () => {
      seq.current++;
      reportBusy(false);
    };
  }, [server?.id, server?.baseUrl, server?.token, feature, load, reportBound, reportBusy]);

  useFocusEffect(
    useCallback(() => {
      focusedRef.current = true;
      if (mountedOnce.current) {
        onReturnFocusRef.current?.();
      } else {
        mountedOnce.current = true;
      }
      load();
      return () => {
        focusedRef.current = false;
        seq.current++;
        reportBusy(false);
      };
    }, [load, reportBusy]),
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
    if (picked === EMPTY_ID) return;
    if (picked === NEW_ID) {
      setCreating({ openedGen: serverGen.current });
      return;
    }
    if (picked === MANAGE_ID) {
      router.push({ pathname: '/config/api-keys', params: { serverId: server.id } } as never);
      return;
    }
    const targetId = picked === NONE_ID ? null : picked;
    const reqId = ++seq.current;
    reportBusy(true);
    bindApiKey(server, feature, targetId)
      .then((next) => {
        if (reqId !== seq.current) return;
        setLoadError('');
        setSnapshot(next);
        reportBound(next);
        // Libera o contador externo antes de notificar o pai, permitindo que a recarga rode se não houver outro vínculo em curso.
        reportBusy(false);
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
        if (reqId === seq.current) reportBusy(false);
      });
  };

  if (loadError && !snapshot) {
    return (
      <>
        <Notice text={loadError} error />
        <MachineRow
          title={m.lista_tentar_novamente()}
          action
          disabled={loading}
          onPress={load}
        />
      </>
    );
  }

  const valueText =
    !snapshot
      ? m.comum_carregando()
      : current
        ? entryOptionLabel(current, multi)
        : noneText;

  return (
    <>
      <PickerRow
        title={title ?? m.api_keys_select_label()}
        description={description ?? m.api_keys_select_hint()}
        value={valueText}
        error={loadError || undefined}
        disabled={disabled || busy || !snapshot}
        options={[
          { id: NONE_ID, title: noneText, selected: !current },
          ...(compat.length
            ? compat.map((k) => ({
                id: k.id,
                title: entryOptionLabel(k, multi),
                selected: k.id === current?.id,
              }))
            : [{ id: EMPTY_ID, title: m.api_keys_empty_hint(), selected: false, disabled: true }]),
          { id: NEW_ID, title: addText, selected: false },
          { id: MANAGE_ID, title: m.api_keys_select_manage(), selected: false },
        ]}
        onPick={onPick}
        page={page}
        leading={leading}
      />
      {creating ? (
        <ApiKeySheet
          key={`${creating.openedGen}:${server.id}:${feature}`}
          server={server}
          entry={null}
          existing={snapshot?.keys ?? []}
          bindFeature={feature}
          onClose={() =>
            setCreating((cur) => (cur?.openedGen === creating.openedGen ? null : cur))
          }
          onChanged={(next) => {
            if (creating.openedGen !== serverGen.current) return;
            seq.current++;
            setLoading(false);
            setLoadError('');
            setSnapshot(next);
            reportBound(next);
            onChanged?.();
          }}
        />
      ) : null}
    </>
  );
}
