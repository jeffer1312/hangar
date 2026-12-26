import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { Pressable, ScrollView, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { useReducedMotion } from 'react-native-reanimated';
import * as Clipboard from 'expo-clipboard';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  answerVaultRequest,
  type Server,
  type ServerBucket,
  type VaultAnswer,
  type VaultEvent,
  type VaultRequest,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { useSessions } from '../../stores/sessions';
import { useIdentities } from '../pair/identities';
import { useSettingsColors } from '../config/colors';
import { InfoNotice } from '../config/InfoNotice';
import { openVaultRequest, useVaultTarget, type VaultTarget } from './target';
import { vaultErrorText } from './errors';
import { earliestExpiry, parseVaultOrigin, vaultPreviewSubtitle, vaultSubIcon, vaultUseLabel } from './requestFormat';
import { VaultApprovalRows } from './VaultApprovalRows';
import { VaultEntryForm } from './VaultEntryForm';
import { VaultErrorBanner, VaultPillButton, VaultTimerChip } from './VaultPasskeyParts';
import { VaultRequestNotice } from './VaultRequestNotice';
import * as m from '@hangar/core/src/paraglide/messages';

const EMPTY_VAULT: Record<string, VaultEvent> = {};
const EMPTY_BUCKETS: ServerBucket[] = [];
const EMPTY_SERVERS: Server[] = [];
const CLOSE_HIT_SLOP = { top: 7, bottom: 7, left: 7, right: 7 };
const CONFIRM_HOLD_MS = 280;

// Respondido aqui some do aviso e da folha na hora; o evento seguinte da máquina confirma.
const doneIds = new Set<string>();
const listeners = new Set<() => void>();
let answeredVersion = 0;

function markAnswered(id: string) {
  doneIds.add(id);
  answeredVersion += 1;
  listeners.forEach((fn) => fn());
}

function subscribeAnswered(fn: () => void) {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

// O alvo aberto agora: a resposta chega depois do await, e a folha só avança se continuar no mesmo alvo.
let activeTarget: VaultTarget | null = null;
const sameTarget = (a: VaultTarget | null, b: VaultTarget) => !!a && a.serverId === b.serverId && a.requestId === b.requestId;

const liveServers = (byServer: ServerBucket[]) => byServer.filter((b) => !b.error && b.loaded);
const pendingRequests = (event: VaultEvent | undefined) => (event?.requests ?? []).filter((r) => !doneIds.has(r.id));

function useVaultEvents() {
  useSyncExternalStore(subscribeAnswered, () => answeredVersion);
  return useSessions((s) => s.vault) ?? EMPTY_VAULT;
}

function waitingByMachine(byServer: ServerBucket[], events: Record<string, VaultEvent>) {
  return liveServers(byServer).flatMap((b) => {
    const list = pendingRequests(events[b.server.id]);
    return list.length ? [{ server: b.server, label: b.label ?? b.server.label, requests: list }] : [];
  });
}

/** Aviso por máquina com pedido do cofre aberto (a máquina do aviso é a dona). */
export function VaultRequests({ byServer }: { byServer: ServerBucket[] }) {
  const events = useVaultEvents();
  return (
    <>
      {waitingByMachine(byServer, events).map(({ server, label, requests }) => {
        const count = requests.length;
        const single = count === 1 ? requests[0] : null;
        const title = single
          ? single.kind === 'entry'
            ? m.vault_app_notice_entry_title({ label: single.label ?? m.vault_app_request_entry() })
            : (single.entry_name ?? m.vault_app_request_entry())
          : m.vault_app_notice_vault_machine({ label });
        const subtitle = single
          ? single.kind === 'entry'
            ? m.vault_app_notice_entry_hint()
            : [parseVaultOrigin(single.origin).session, vaultUseLabel(single.use)].filter(Boolean).join(' · ')
          : m.vault_app_requests_waiting({ count });
        const actionLabel = single
          ? single.kind === 'entry'
            ? m.vault_app_provide()
            : m.vault_app_review()
          : m.vault_app_open();
        return (
          <VaultRequestNotice
            key={server.id}
            title={title}
            subtitle={subtitle}
            actionLabel={actionLabel}
            subIcon={single ? vaultSubIcon(single) : undefined}
            count={count}
            expiresAt={earliestExpiry(requests)}
            accessibilityLabel={m.vault_app_requests_title({ label, count })}
            accessibilityHint={m.vault_app_requests_open()}
            onPress={() => openVaultRequest({ serverId: server.id, requestId: null })}
          />
        );
      })}
    </>
  );
}

/** Botão de chave com a contagem, para barras sem espaço para o aviso (as três formas da barra do tablet). */
export function VaultRequestsButton({ style }: { style?: StyleProp<ViewStyle> }) {
  const { theme } = useUnistyles();
  const events = useVaultEvents();
  const byServer = useSessions((s) => s.byServer) ?? EMPTY_BUCKETS;
  const open = waitingByMachine(byServer, events);
  if (!open.length) return null;
  const first = open.reduce((a, b) => (b.requests.length > a.requests.length ? b : a));
  const count = open.reduce((n, b) => n + b.requests.length, 0);
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={m.vault_app_requests_title({ label: first.label, count: first.requests.length })}
      accessibilityHint={m.vault_app_requests_open()}
      style={[style, styles.tabletButton]}
      onPress={() => {
        haptic.selection();
        openVaultRequest({ serverId: first.server.id, requestId: null });
      }}
    >
      <Icon name="KeyRound" size={20} color={theme.tokens.status.warning} />
      <Text style={[styles.tabletCount, { color: theme.tokens.status.warning }]}>{count}</Text>
    </Pressable>
  );
}

/** Pedido feito pela sessão aberta: aparece no chat dela, acima do compositor. */
export function SessionVaultRequests({ serverId, name }: { serverId: string; name: string }) {
  const events = useVaultEvents();
  const servers = useSessions((s) => s.servers) ?? EMPTY_SERVERS;
  const liveIds = useSessions((s) => liveServers(s.byServer ?? EMPTY_BUCKETS).map((b) => b.server.id).join('\n'));
  const live = useMemo(() => new Set(liveIds.split('\n')), [liveIds]);
  const id = useIdentities(servers).identities.get(serverId);
  // Sem o identificador da máquina, o cofre pode morar em outra dona: casa pelo sufixo da sessão.
  const fromHere = (origin: string) => (id ? origin === `${id}::${name}` : origin.endsWith(`::${name}`));
  const mine = Object.entries(events)
    .filter(([owner]) => live.has(owner))
    .flatMap(([owner, event]) => pendingRequests(event).filter((r) => fromHere(r.origin)).map((item) => ({ owner, item })));

  return (
    <>
      {mine.map(({ owner, item }) => {
        const preview = vaultPreviewSubtitle(item);
        const title = item.kind === 'entry'
          ? m.vault_app_notice_entry_title({ label: item.label ?? m.vault_app_request_entry() })
          : (item.entry_name ?? m.vault_app_request_entry());
        const accessibilityLabel = item.kind === 'entry'
          ? m.vault_app_session_entry({ label: item.label ?? '' })
          : m.vault_app_session_approve({ entry: item.entry_name ?? '' });
        return (
          <VaultRequestNotice
            key={item.id}
            title={title}
            subtitle={preview.text}
            subtitleMono={preview.mono}
            actionLabel={item.kind === 'entry' ? m.vault_app_provide() : m.vault_app_review()}
            subIcon={vaultSubIcon(item)}
            expiresAt={item.expires_at}
            accessibilityLabel={accessibilityLabel}
            accessibilityHint={m.vault_app_requests_open()}
            onPress={() => openVaultRequest({ serverId: owner, requestId: item.id })}
          />
        );
      })}
    </>
  );
}

/** A folha Passkey que responde, montada na raiz do app: abre da lista, do chat e do push. */
export function VaultRequestSheet() {
  const events = useVaultEvents();
  const byServer = useSessions((s) => s.byServer) ?? EMPTY_BUCKETS;
  const target = useVaultTarget((s) => s.target);
  activeTarget = target;
  if (!target) return null;
  const bucket = byServer.find((b) => b.server.id === target.serverId);
  return (
    <VaultSheetBody
      serverId={target.serverId}
      server={bucket?.server ?? null}
      ownerLabel={bucket?.label ?? bucket?.server.label}
      ready={!!bucket?.loaded && !bucket.error && !!events[target.serverId]}
      items={pendingRequests(events[target.serverId])}
      requestId={target.requestId}
    />
  );
}

function VaultSheetBody({
  serverId,
  server,
  ownerLabel,
  ready,
  items,
  requestId,
}: {
  serverId: string;
  server: Server | null;
  ownerLabel?: string;
  ready: boolean;
  items: VaultRequest[];
  requestId: string | null;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const insets = useSafeAreaInsets();
  // Só lê identidades enquanto a folha está aberta (evita polling de servidores offline no boot).
  const servers = useSessions((s) => s.servers) ?? EMPTY_SERVERS;
  const ownerMachineId = useIdentities(servers).identities.get(serverId) ?? server?.id;
  // Mantém o pedido atual montado durante o envio/morph verde caso o SSE chegue antes do 204 ou dos 280 ms.
  const [pinned, setPinned] = useState<VaultRequest | null>(null);
  const close = () => openVaultRequest(null);
  const index = requestId ? items.findIndex((r) => r.id === requestId) : items.length > 0 ? 0 : -1;
  const liveItem = index >= 0 ? items[index] : undefined;
  const pinnedHere = pinned && (!requestId || pinned.id === requestId) ? pinned : undefined;
  const item = liveItem ?? pinnedHere;
  const displayIndex = index >= 0 ? index : 0;

  // Respondido o último pedido aberto pela lista, a folha fecha sozinha.
  useEffect(() => {
    if (ready && !requestId && !item) close();
  }, [ready, requestId, item]);

  const next = () => {
    setPinned(null);
    if (server && sameTarget(activeTarget, { serverId: server.id, requestId })) {
      openVaultRequest({ serverId: server.id, requestId: null });
    }
  };

  return (
    <Sheet open sizes={['medium', 'large']} scrollable onDismiss={close}>
      <KeyboardAvoidingView automaticOffset behavior="padding" style={styles.flex}>
        <ScrollView
          accessibilityLabel={m.vault_app_request_title()}
          keyboardShouldPersistTaps="handled"
          keyboardDismissMode="on-drag"
          contentContainerStyle={[styles.sheetContent, { paddingBottom: insets.bottom + theme.base.space[6] }]}
        >
          <View style={styles.topBar}>
            <View style={styles.metaRow}>
              {item ? <VaultTimerChip expiresAt={item.expires_at} /> : null}
              {item && items.length > 1 ? (
                <View style={[styles.queueChip, { backgroundColor: theme.tokens.fillSubtle }]}>
                  <Text style={[styles.queueText, { color: c.muted }]}>
                    {m.vault_app_queue_position({ current: displayIndex + 1, total: items.length })}
                  </Text>
                </View>
              ) : null}
            </View>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={m.sessao_fechar()}
              hitSlop={CLOSE_HIT_SLOP}
              onPress={close}
              style={({ pressed }) => [
                styles.closeCircle,
                { backgroundColor: theme.tokens.fillSubtle },
                pressed ? { opacity: 0.7 } : null,
              ]}
            >
              <Icon name="X" size={16} color={c.muted} />
            </Pressable>
          </View>

          {!server ? (
            <VaultErrorBanner text={m.vault_app_request_no_server()} />
          ) : !ready ? (
            <InfoNotice text={m.vault_app_loading()} />
          ) : !item ? (
            <View style={styles.goneWrap}>
              <InfoNotice text={m.vault_err_pedido_perdido()} />
              {items.length ? (
                <VaultPillButton label={m.vault_app_request_next()} variant="primary" onPress={next} />
              ) : null}
            </View>
          ) : (
            <RequestCard
              key={item.id}
              server={server}
              ownerLabel={ownerLabel}
              ownerMachineId={ownerMachineId}
              item={item}
              onPin={setPinned}
              onUnpin={() => setPinned(null)}
              onDone={next}
            />
          )}
        </ScrollView>
      </KeyboardAvoidingView>
    </Sheet>
  );
}

function RequestCard({
  server,
  ownerLabel,
  ownerMachineId,
  item: request,
  onPin,
  onUnpin,
  onDone,
}: {
  server: Server;
  ownerLabel?: string;
  ownerMachineId?: string;
  item: VaultRequest;
  onPin: (item: VaultRequest) => void;
  onUnpin: () => void;
  onDone: () => void;
}) {
  const reduced = useReducedMotion();
  const [busy, setBusy] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState('');
  const mounted = useRef(true);
  const inFlight = useRef(false);
  const confirmedRef = useRef(false);
  const confirmTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => () => {
    mounted.current = false;
    if (confirmTimer.current) {
      clearTimeout(confirmTimer.current);
      confirmTimer.current = null;
      if (confirmedRef.current) markAnswered(request.id);
    }
  }, [request.id]);

  const send = async (answer: VaultAnswer, doneText: string, positive: boolean) => {
    if (inFlight.current) return;
    inFlight.current = true;
    onPin(request);
    setBusy(true);
    setError('');
    let holding = false;
    try {
      await answerVaultRequest(server, request.id, answer);
      toast.ok(doneText);
      const finish = () => {
        confirmTimer.current = null;
        markAnswered(request.id);
        onDone();
      };
      if (positive && !reduced && mounted.current) {
        holding = true;
        confirmedRef.current = true;
        setBusy(false);
        setConfirmed(true);
        confirmTimer.current = setTimeout(finish, CONFIRM_HOLD_MS);
        return;
      }
      finish();
    } catch (e) {
      onUnpin();
      const code = (e as { code?: unknown } | null)?.code;
      // Pedido que outra tela respondeu ou que expirou não volta: o cartão sai e o motivo vai no aviso.
      if (code === 'erro_interacao_desatualizada' || code === 'erro_cofre_pedido_respondido' || code === 'erro_cofre_pedido_perdido') {
        markAnswered(request.id);
        toast.erro(vaultErrorText(e));
        onDone();
        return;
      }
      if (mounted.current) setError(vaultErrorText(e));
      haptic.error();
    } finally {
      if (!holding) {
        inFlight.current = false;
        if (mounted.current) setBusy(false);
      }
    }
  };

  const iid = request.interaction_id;

  if (request.kind === 'approve') {
    return (
      <VaultApprovalRows
        request={request}
        busy={busy}
        confirmed={confirmed}
        ownerLabel={ownerLabel}
        ownerMachineId={ownerMachineId}
        notice={<VaultErrorBanner text={error} />}
        onCopyTarget={(target) => Clipboard.setStringAsync(target)}
        onAllow={() => void send({ interaction_id: iid, decision: 'allow' }, m.vault_app_allowed(), true)}
        onDeny={() => void send({ interaction_id: iid, decision: 'deny' }, m.vault_app_denied(), false)}
      />
    );
  }

  return (
    <VaultEntryForm
      request={request}
      busy={busy}
      confirmed={confirmed}
      error={error}
      onSave={({ password, keep, name, policy }) =>
        void send(
          { interaction_id: iid, decision: 'save', password, keep, name, policy },
          keep ? m.vault_app_saved() : m.vault_app_sent_once(),
          true,
        )
      }
      onDecline={() => void send({ interaction_id: iid, decision: 'decline' }, m.vault_app_declined(), false)}
    />
  );
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  sheetContent: {
    paddingHorizontal: theme.base.space[5],
    paddingTop: theme.base.space[1],
    gap: theme.base.space[3],
  },
  topBar: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    gap: theme.base.space[2],
  },
  metaRow: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
    flex: 1,
    minWidth: 0,
  },
  queueChip: {
    paddingVertical: theme.base.space[1],
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.full,
  },
  queueText: {
    fontSize: theme.base.text.xxs,
    fontWeight: theme.base.weight.semibold,
    fontVariant: ['tabular-nums'],
  },
  closeCircle: {
    width: 30,
    height: 30,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
  },
  goneWrap: { gap: theme.base.space[3] },
  tabletButton: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[0.5] },
  tabletCount: { fontSize: theme.base.text.xs, fontVariant: ['tabular-nums'] },
}));
