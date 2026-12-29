import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, SectionList, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useLocalSearchParams, useRouter } from 'expo-router';
import { machinesAllDown, type AggSession } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useAparencia } from '../../stores/aparencia';
import { deliverShared, NEW_CONVERSATION, sharedKey } from '../../stores/sharedIntake';
import { useSessions } from '../../stores/sessions';
import { superficie } from '../../theme/superficie';
import type { PickedAttachment } from '../../ui/attachmentPicker';
import { Icon } from '../../ui/Icon';
import { ScrollWatch, useScrollWatch } from '../../ui/onScreen';
import { Screen } from '../../ui/Screen';
import { toast } from '../../ui/Toast';
import { dropCopy } from '../attachments/composerAttachments';
import { pickKey } from '../pair/groupPairs';
import { SessionRow } from '../sessions/SessionRow';
import { SessionSectionCard, SessionSectionHeader } from '../sessions/SessionSection';
import { useListedRows } from '../sessions/useListedRows';
import { forgetIncomingShare, keepSharedFile, readIncomingShare, type IncomingShare } from './incomingShare';
import { NewWithShare, SharePreview } from './SharePreview';
import { shareTargets } from './shareTargets';

type Incoming = 'loading' | 'failed' | IncomingShare;

/** Aberta pelo Compartilhar do sistema: a pessoa escolhe a conversa, e o que veio espera no campo dela. */
export function ShareToScreen() {
  const router = useRouter();
  const scrollWatch = useScrollWatch();
  const { theme } = useUnistyles();
  // Muda a cada compartilhamento: com a tela aberta, o segundo toma o lugar do primeiro.
  const { at } = useLocalSearchParams<{ at?: string }>();
  const [incoming, setIncoming] = useState<Incoming>('loading');
  const [saving, setSaving] = useState(false);
  const [search, setSearch] = useState('');
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const alive = useRef(true);
  const shown = useRef(at);
  shown.current = at;
  const rows = useListedRows();
  const byServer = useSessions((s) => s.byServer);
  const machineOrder = useAparencia((s) => s.machineOrder);
  const sections = useMemo(() => shareTargets(rows, search, machineOrder, collapsed), [rows, search, machineOrder, collapsed]);

  useEffect(() => useSessions.getState().retain(), []);
  useEffect(() => {
    let current = true;
    setIncoming('loading');
    readIncomingShare()
      .then((share) => { if (current) setIncoming(share ?? 'failed'); })
      .catch((e: unknown) => { console.warn('shared_read_failed', e); if (current) setIncoming('failed'); });
    return () => { current = false; };
  }, [at]);
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; void forgetIncomingShare(); };
  }, []);

  const close = () => { if (router.canGoBack()) router.back(); else router.replace('/'); };

  const deliver = useCallback(async (key: string, name: string, open: () => void) => {
    if (saving || typeof incoming === 'string') return;
    setSaving(true);
    const files: PickedAttachment[] = [];
    try {
      for (const file of incoming.files) files.push(await keepSharedFile(file));
    } catch (e) {
      console.warn('shared_keep_failed', e);
      for (const f of files) dropCopy(f.uri);
      if (alive.current) { setSaving(false); toast.erro(m.share_in_keep_failed()); }
      return;
    }
    // Fechou a tela no meio da cópia: desistiu.
    if (!alive.current) { for (const f of files) dropCopy(f.uri); return; }
    deliverShared(key, { files, text: incoming.text });
    if (shown.current === at) { open(); return; }
    // Outro compartilhamento chegou durante a cópia: a tela agora é dele.
    setSaving(false);
    toast.ok(m.share_in_waiting({ name }));
  }, [incoming, saving, at]);

  const pick = useCallback((s: AggSession) => {
    void deliver(sharedKey(s.serverId, s.name), s.name, () => {
      const href = `/s/${s.serverId}/${s.name}` as never;
      if (router.canGoBack()) router.dismissTo(href);
      else { router.replace('/'); router.push(href); }
    });
  }, [deliver, router]);
  const startNew = () => { void deliver(NEW_CONVERSATION, m.home_new_conversation(), () => router.dismissTo('/?compose=1' as never)); };

  const toggle = (id: string) => setCollapsed((now) => {
    const next = new Set(now);
    if (!next.delete(id)) next.add(id);
    return next;
  });

  const muted = theme.tokens.text.muted;
  const share = typeof incoming === 'string' ? null : incoming;
  const down = byServer.filter((b) => b.error);
  const pending = byServer.filter((b) => !b.error && !b.loaded && !b.server.inviteEnded);
  return (
    <Screen>
      <View style={styles.top}>
        <Text style={[styles.title, { color: theme.tokens.text.primary }]} accessibilityRole="header">{m.share_in_title()}</Text>
        {saving ? <ActivityIndicator /> : null}
        <Pressable onPress={close} style={[styles.close, { backgroundColor: superficie(theme, 0.6) }]} accessibilityRole="button" accessibilityLabel={m.native_close()}>
          <Icon name="X" size={18} color={theme.tokens.text.primary} />
        </Pressable>
      </View>
      {!share ? (
        <View style={styles.empty}>
          {incoming === 'loading' ? <ActivityIndicator /> : null}
          <Text style={[styles.emptyText, { color: muted }]} accessibilityRole={incoming === 'failed' ? 'alert' : undefined}>
            {incoming === 'loading' ? m.comum_carregando() : m.share_in_read_failed()}
          </Text>
        </View>
      ) : (
        <ScrollWatch.Provider value={scrollWatch.value}>
        <SectionList
          sections={sections}
          keyExtractor={(s) => pickKey(s.serverId, s.name)}
          onScroll={scrollWatch.onScroll}
          scrollEventThrottle={100}
          stickySectionHeadersEnabled={false}
          keyboardShouldPersistTaps="handled"
          keyboardDismissMode="on-drag"
          automaticallyAdjustKeyboardInsets
          contentContainerStyle={styles.list}
          pointerEvents={saving ? 'none' : 'auto'}
          style={saving && styles.saving}
          ListHeaderComponent={(
            <View style={styles.head}>
              <SharePreview share={share} />
              <View style={[styles.field, { backgroundColor: superficie(theme, 0.6) }]}>
                <Icon name="Search" size={16} color={muted} />
                <TextInput value={search} onChangeText={setSearch} placeholder={m.lista_buscar()} placeholderTextColor={muted}
                  accessibilityLabel={m.lista_filtrar()} returnKeyType="search" autoCapitalize="none" autoCorrect={false}
                  style={[styles.input, { color: theme.tokens.text.primary }]} />
                {search ? (
                  <Pressable onPress={() => setSearch('')} hitSlop={14} accessibilityRole="button" accessibilityLabel={m.lista_filtro_limpar()}>
                    <Icon name="X" size={16} color={muted} />
                  </Pressable>
                ) : null}
              </View>
              <NewWithShare share={share} onPress={startNew} />
            </View>
          )}
          renderSectionHeader={({ section }) => <SessionSectionHeader section={section} onToggle={toggle} />}
          renderItem={({ item, section, index }) => (
            <SessionSectionCard index={index} total={section.data.length}>
              <SessionRow session={item} compact mostrarServidor={false} hiddenBadge onPress={pick} />
            </SessionSectionCard>
          )}
          ListEmptyComponent={machinesAllDown(byServer) ? null : (
            <View style={styles.empty}>
              {pending.length ? <ActivityIndicator /> : null}
              <Text style={[styles.emptyText, { color: muted }]}>
                {pending.length ? m.lista_carregando() : search.trim() ? m.lista_vazia_filtro() : m.share_in_no_sessions()}
              </Text>
            </View>
          )}
          ListFooterComponent={down.length || (pending.length && sections.length) ? (
            <View>
              {sections.length ? pending.map((b) => (
                <Text key={b.server.id} style={[styles.down, { color: muted }]}>{`${b.server.label}: ${m.lista_carregando()}`}</Text>
              )) : null}
              {down.map((b) => (
                <Text key={b.server.id} style={[styles.down, { color: theme.tokens.status.error }]} accessibilityRole="alert">
                  {b.error === 'offline' ? m.lista_servidor_offline({ label: b.server.label }) : `${b.server.label}: ${b.error}`}
                </Text>
              ))}
            </View>
          ) : null}
        />
        </ScrollWatch.Provider>
      )}
    </Screen>
  );
}

const styles = StyleSheet.create((theme) => ({
  top: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[2] },
  title: { flex: 1, fontSize: theme.base.text.xl, fontWeight: theme.base.weight.semibold },
  close: { width: 44, height: 44, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  list: { flexGrow: 1, paddingHorizontal: theme.base.space[3], paddingBottom: theme.base.space[4] },
  saving: { opacity: 0.5 },
  head: { gap: theme.base.space[2], paddingBottom: theme.base.space[2] },
  field: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.lg },
  input: { flex: 1, fontSize: theme.base.text.base, paddingVertical: theme.base.space[2] },
  empty: { alignItems: 'center', gap: theme.base.space[2], padding: theme.base.space[6] },
  emptyText: { fontSize: theme.base.text.sm, textAlign: 'center' },
  down: { fontSize: theme.base.text.sm, paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[1.5] },
}));
