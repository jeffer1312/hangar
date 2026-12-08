import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import * as Clipboard from 'expo-clipboard';
import {
  createOrg,
  createOrgJoinInvite,
  deleteOrgAvatar,
  getOrgProfile,
  joinOrg,
  listOrgJoinInvites,
  listOrgMembers,
  listOrgs,
  orgPhotoSupported,
  rememberOrgMembers,
  removeOrgMember,
  revokeOrgJoinInvite,
  updateOrgMemberRole,
  updateOrgProfile,
  uploadOrgAvatar,
  type OrgJoinInvite,
  type OrgMember,
  type OrgProfile,
  type OrgSummary,
} from '@hangar/core';
import { Pagina } from '../config/Pagina';
import { SectionCard } from '../config/SectionCard';
import { useSettingsColors } from '../config/colors';
import { useServers } from '../../stores/servers';
import { haptic } from '../../ui/haptics';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';
import {
  formatMemberLabel,
  isConnectUnlinkedError,
  JOIN_INVITE_DEFAULT,
  JOIN_INVITE_PERMANENT,
  joinInviteUsageText,
  orgAvatarErrorText,
  orgErrorText,
  suggestSlugFromName,
} from './helpers';
import { OrgPhoto } from './OrgPhoto';
import { useTourAnchor } from '../tour/TourAnchor';

type LoadState =
  | { kind: 'loading' }
  | { kind: 'no_server' }
  | { kind: 'connect_off' }
  | { kind: 'error'; error: string }
  | {
      kind: 'ready';
      profile: OrgProfile;
      orgs: OrgSummary[];
      members: Record<string, OrgMember[]>;
      memberErrors: Record<string, string>;
    };

export default function CompanyScreen() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const ready = useServers((s) => s.ready);
  const server = useServers((s) => s.active());
  const serverKey = server ? `${server.id}@${server.baseUrl}:${server.token}` : '';

  const [state, setState] = useState<LoadState>({ kind: 'loading' });
  // Lido depois de um await: o valor do render em que a ação começou pode estar velho.
  const stateRef = useRef(state);
  stateRef.current = state;
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [joinInvitesState, setJoinInvitesState] = useState<{
    serverKey: string;
    slug: string;
    status: 'loading' | 'ready' | 'error';
    items: OrgJoinInvite[];
    error: string | null;
  } | null>(null);
  const [displayName, setDisplayName] = useState('');
  const [newName, setNewName] = useState('');
  const [newSlug, setNewSlug] = useState('');
  const [joinCode, setJoinCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [photoUploading, setPhotoUploading] = useState(false);
  const [photoRemoving, setPhotoRemoving] = useState(false);
  const photoAnchor = useTourAnchor(state.kind === 'ready' && orgPhotoSupported(state.profile) ? 'settings-company-photo' : null);
  const seq = useRef(0);
  const invitesSeq = useRef(0);
  const selectedSlugRef = useRef<string | null>(null);
  selectedSlugRef.current = selectedSlug;
  const serverKeyRef = useRef(serverKey);
  serverKeyRef.current = serverKey;

  const loadJoinInvites = useCallback(async (slug: string, expectedServerKey: string) => {
    if (!server || serverKeyRef.current !== expectedServerKey) return;
    const reqId = ++invitesSeq.current;
    setJoinInvitesState({ serverKey: expectedServerKey, slug, status: 'loading', items: [], error: null });
    try {
      const res = await listOrgJoinInvites(server, slug);
      if (reqId !== invitesSeq.current || selectedSlugRef.current !== slug || serverKeyRef.current !== expectedServerKey) return;
      setJoinInvitesState({ serverKey: expectedServerKey, slug, status: 'ready', items: res.invites, error: null });
    } catch (err) {
      if (reqId !== invitesSeq.current || selectedSlugRef.current !== slug || serverKeyRef.current !== expectedServerKey) return;
      setJoinInvitesState({ serverKey: expectedServerKey, slug, status: 'error', items: [], error: orgErrorText(err) });
    }
  }, [server]);

  const load = useCallback(async (preferredSlug?: string) => {
    const currentKey = serverKey;
    if (!server) {
      setState({ kind: 'no_server' });
      setJoinInvitesState(null);
      return;
    }
    if (serverKeyRef.current !== currentKey) return;
    const n = ++seq.current;
    setState({ kind: 'loading' });
    setJoinInvitesState(null);
    invitesSeq.current += 1;
    try {
      const [profile, { orgs }] = await Promise.all([getOrgProfile(server), listOrgs(server)]);
      const memberErrors: Record<string, string> = Object.create(null);
      const entries = await Promise.all(
        orgs.map(async (org) => {
          try {
            const res = await listOrgMembers(server, org.slug);
            // O cabeçalho da sessão compartilhada lê a mesma lista para a foto.
            rememberOrgMembers(server, org.slug, res.members);
            return [org.slug, res.members] as const;
          } catch (err) {
            memberErrors[org.slug] = orgErrorText(err);
            return [org.slug, [] as OrgMember[]] as const;
          }
        }),
      );
      if (n !== seq.current || serverKeyRef.current !== currentKey) return;
      const members: Record<string, OrgMember[]> = Object.assign(Object.create(null), Object.fromEntries(entries));
      setDisplayName(profile.display_name ?? '');
      setState({ kind: 'ready', profile, orgs, members, memberErrors });
      const want = preferredSlug ?? selectedSlugRef.current;
      const activeOrg = orgs.find((o) => o.slug === want) ?? orgs[0] ?? null;
      selectedSlugRef.current = activeOrg?.slug ?? null;
      setSelectedSlug(activeOrg?.slug ?? null);
      if (activeOrg && activeOrg.role === 'admin') {
        void loadJoinInvites(activeOrg.slug, currentKey);
      } else {
        setJoinInvitesState(null);
      }
    } catch (err) {
      if (n !== seq.current || serverKeyRef.current !== currentKey) return;
      if (isConnectUnlinkedError(err)) {
        setState({ kind: 'connect_off' });
      } else {
        setState({ kind: 'error', error: orgErrorText(err) });
      }
    }
  }, [server, serverKey, loadJoinInvites]);

  useEffect(() => {
    if (!ready) return;
    if (!server) {
      seq.current += 1;
      invitesSeq.current += 1;
      setJoinInvitesState(null);
      setState({ kind: 'no_server' });
      return;
    }
    void load();
  }, [ready, serverKey]);

  const runAction = async (fn: (isCurrent: () => boolean) => Promise<void>) => {
    if (busy) return;
    const originKey = serverKey;
    const isCurrent = () => serverKeyRef.current === originKey;
    setBusy(true);
    try {
      await fn(isCurrent);
    } catch (err) {
      if (isCurrent()) toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveProfile = () => {
    if (!server) return;
    void runAction(async (isCurrent) => {
      const clean = displayName.trim();
      await updateOrgProfile(server, clean || null);
      if (!isCurrent()) return;
      haptic.success();
      toast.ok(m.company_profile_saved());
      await load();
    });
  };

  // A foto própria muda só a versão: o perfil e a própria linha em cada empresa, sem reler tudo. O cabeçalho da
  // sessão compartilhada lê as mesmas listas guardadas.
  const setOwnPhotoVersion = (version: number) => {
    const prev = stateRef.current;
    if (!server || prev.kind !== 'ready') return;
    const own = prev.profile.account;
    const members: Record<string, OrgMember[]> = Object.create(null);
    for (const [slug, list] of Object.entries(prev.members)) {
      members[slug] = list.map((x) => (x.account === own ? { ...x, avatar_version: version } : x));
    }
    const next = { ...prev, profile: { ...prev.profile, avatar_version: version }, members };
    stateRef.current = next;
    setState(next);
    for (const [slug, list] of Object.entries(members)) {
      if (!Object.hasOwn(prev.memberErrors, slug)) rememberOrgMembers(server, slug, list);
    }
  };

  const handleUploadPhoto = () => {
    if (!server) return;
    void runAction(async (isCurrent) => {
      setPhotoUploading(true);
      try {
        // Carregado só no toque: a tela não arrasta o seletor e o cache de imagem junto.
        const { pickOrgAvatar } = await import('./orgAvatarUpload');
        const photo = await pickOrgAvatar();
        if (!photo || !isCurrent()) return;
        const saved = await uploadOrgAvatar(server, photo.contentType, photo.dataBase64);
        if (!isCurrent()) return;
        haptic.success();
        toast.ok(m.company_photo_saved());
        setOwnPhotoVersion(saved.avatar_version);
      } catch (err) {
        if (isCurrent()) haptic.error();
        throw new Error(orgAvatarErrorText(err));
      } finally {
        setPhotoUploading(false);
      }
    });
  };

  const handleRemovePhoto = () => {
    if (!server) return;
    void runAction(async (isCurrent) => {
      setPhotoRemoving(true);
      try {
        await deleteOrgAvatar(server);
        if (!isCurrent()) return;
        haptic.success();
        toast.ok(m.company_photo_removed());
        setOwnPhotoVersion(0);
      } finally {
        setPhotoRemoving(false);
      }
    });
  };

  const handleCreate = () => {
    if (!server) return;
    const name = newName.trim();
    const slug = (newSlug.trim() || suggestSlugFromName(name)).toLowerCase();
    if (!name || !slug) {
      toast.erro(m.company_slug_hint());
      return;
    }
    void runAction(async (isCurrent) => {
      const created = await createOrg(server, slug, name);
      if (!isCurrent()) return;
      setNewName('');
      setNewSlug('');
      selectedSlugRef.current = created.slug;
      setSelectedSlug(created.slug);
      haptic.success();
      await load(created.slug);
    });
  };

  const handleJoin = () => {
    if (!server || !joinCode.trim()) return;
    void runAction(async (isCurrent) => {
      const joined = await joinOrg(server, joinCode);
      if (!isCurrent()) return;
      setJoinCode('');
      selectedSlugRef.current = joined.slug;
      setSelectedSlug(joined.slug);
      haptic.success();
      await load(joined.slug);
    });
  };

  const currentOrg = state.kind === 'ready'
    ? (state.orgs.find((o) => o.slug === selectedSlug) ?? state.orgs[0] ?? null)
    : null;
  const generateJoinInvite = (limits: { max_uses: number; ttl_days: number }) => {
    if (!server || !currentOrg) return;
    const slug = currentOrg.slug;
    const key = serverKey;
    void runAction(async (isCurrent) => {
      await createOrgJoinInvite(server, slug, limits);
      if (!isCurrent()) return;
      if (selectedSlugRef.current === slug) await loadJoinInvites(slug, key);
      haptic.success();
    });
  };

  const currentMembers = state.kind === 'ready' && currentOrg && Object.hasOwn(state.members, currentOrg.slug)
    ? state.members[currentOrg.slug]
    : [];
  const currentMembersError = state.kind === 'ready' && currentOrg && Object.hasOwn(state.memberErrors, currentOrg.slug)
    ? state.memberErrors[currentOrg.slug]
    : null;
  const activeJoinInvites = currentOrg && joinInvitesState && joinInvitesState.serverKey === serverKey && joinInvitesState.slug === currentOrg.slug
    ? joinInvitesState
    : null;

  return (
    <Pagina>
      <Text style={[styles.subtitle, { color: c.muted }]}>{m.company_subtitle()}</Text>

      {state.kind === 'loading' ? (
        <View style={styles.center}>
          <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_loading()} />
        </View>
      ) : state.kind === 'no_server' ? (
        <SectionCard icon="Server" title={m.company_no_server_title()}>
          <View style={styles.pad}>
            <Text style={[styles.body, { color: c.muted }]}>{m.company_no_server_body()}</Text>
            <Pressable
              accessibilityRole="button"
              onPress={() => router.push('/config/maquinas' as never)}
              style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }]}
            >
              <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>{m.company_open_machines()}</Text>
            </Pressable>
          </View>
        </SectionCard>
      ) : state.kind === 'connect_off' ? (
        <SectionCard icon="Globe" title={m.company_connect_off_title()}>
          <View style={styles.pad}>
            <Text style={[styles.body, { color: c.muted }]}>{m.company_connect_off_body()}</Text>
            <Pressable
              accessibilityRole="button"
              onPress={() => router.push('/connect' as never)}
              style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }]}
            >
              <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>{m.company_open_connect()}</Text>
            </Pressable>
          </View>
        </SectionCard>
      ) : state.kind === 'error' ? (
        <SectionCard icon="CircleAlert" tone="danger" title={m.native_settings_page_company()}>
          <View style={styles.pad}>
            <Text style={[styles.body, { color: theme.tokens.status.error }]}>
              {m.company_load_failed({ error: state.error })}
            </Text>
            <Pressable
              accessibilityRole="button"
              onPress={() => void load()}
              style={[styles.outlineBtn, { borderColor: c.border }]}
            >
              <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_retry()}</Text>
            </Pressable>
          </View>
        </SectionCard>
      ) : (
        <>
          <SectionCard icon="User" title={m.company_profile_title()}>
            <View style={styles.pad}>
              <View style={styles.photoRow}>
                <OrgPhoto
                  server={server}
                  slug={currentOrg?.slug}
                  account={state.profile.account}
                  displayName={state.profile.display_name}
                  avatarUrl={state.profile.avatar_url}
                  avatarVersion={state.profile.avatar_version}
                  size={48}
                />
                {/* Sem avatar_version o Connect não aceita foto: enviar falharia ou apagaria o nome. */}
                {orgPhotoSupported(state.profile) ? (
                  <View ref={photoAnchor.ref} onLayout={photoAnchor.onLayout} collapsable={false} style={styles.flexBtn}>
                    <Pressable
                      accessibilityRole="button"
                      // Enviando, o texto vira o indicador: sem o rótulo o leitor de tela anunciaria um botão sem nome.
                      accessibilityLabel={m.company_photo_upload()}
                      accessibilityState={{ busy: photoUploading, disabled: busy }}
                      disabled={busy}
                      onPress={handleUploadPhoto}
                      style={[styles.outlineBtn, { borderColor: c.border, opacity: busy ? 0.5 : 1 }]}
                    >
                      {photoUploading ? (
                        <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_photo_upload()} />
                      ) : (
                        <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_photo_upload()}</Text>
                      )}
                    </Pressable>
                  </View>
                ) : null}
                {(state.profile.avatar_version ?? 0) > 0 ? (
                  <Pressable
                    accessibilityRole="button"
                    accessibilityLabel={m.company_photo_remove()}
                    accessibilityState={{ busy: photoRemoving, disabled: busy }}
                    disabled={busy}
                    onPress={handleRemovePhoto}
                    style={[styles.outlineBtn, styles.flexBtn, { borderColor: c.border, opacity: busy ? 0.5 : 1 }]}
                  >
                    <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.company_photo_remove()}</Text>
                  </Pressable>
                ) : null}
              </View>
              {orgPhotoSupported(state.profile) ? (
                <Text style={[styles.hint, { color: c.muted }]}>{m.company_photo_hint()}</Text>
              ) : null}
              <Text style={[styles.hint, { color: c.muted }]}>
                {m.company_profile_hint({ account: state.profile.account })}
              </Text>
              <TextInput
                value={displayName}
                onChangeText={setDisplayName}
                placeholder={m.company_display_name_placeholder()}
                placeholderTextColor={c.faint}
                editable={!busy}
                style={[styles.input, { color: c.text, borderColor: c.border, backgroundColor: c.inset }]}
              />
              <Pressable
                accessibilityRole="button"
                disabled={busy}
                onPress={handleSaveProfile}
                style={[styles.outlineBtn, { borderColor: c.border, opacity: busy ? 0.5 : 1 }]}
              >
                <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_profile_save()}</Text>
              </Pressable>
            </View>
          </SectionCard>

          {state.orgs.length === 0 ? (
            <SectionCard icon="Users" title={m.company_empty_title()}>
              <View style={styles.pad}>
                <Text style={[styles.body, { color: c.muted }]}>{m.company_empty_body()}</Text>
              </View>
            </SectionCard>
          ) : (
            <>
              {state.orgs.length > 1 ? (
                <View style={styles.chips}>
                  {state.orgs.map((org) => {
                    const active = org.slug === currentOrg?.slug;
                    return (
                      <Pressable
                        key={org.slug}
                        accessibilityRole="button"
                        onPress={() => {
                          selectedSlugRef.current = org.slug;
                          setSelectedSlug(org.slug);
                          invitesSeq.current += 1;
                          setJoinInvitesState(null);
                          if (org.role === 'admin') void loadJoinInvites(org.slug, serverKey);
                        }}
                        style={[
                          styles.chip,
                          { borderColor: active ? theme.tokens.accent.base : c.border },
                          active && { backgroundColor: theme.tokens.accent.dim },
                        ]}
                      >
                        <Text style={[styles.chipText, { color: active ? theme.tokens.accent.base : c.text }]}>
                          {org.name} ({org.member_count})
                        </Text>
                      </Pressable>
                    );
                  })}
                </View>
              ) : null}

              {currentOrg ? (
                <SectionCard icon="Users" title={`${currentOrg.name} · ${m.company_members_title({ n: String(currentMembers.length) })}`}>
                  <View style={styles.pad}>
                    {currentMembersError ? (
                      <>
                        <Text style={[styles.body, { color: theme.tokens.status.error }]}>{currentMembersError}</Text>
                        <Pressable
                          accessibilityRole="button"
                          onPress={() => void load(currentOrg.slug)}
                          style={[styles.outlineBtn, { borderColor: c.border }]}
                        >
                          <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_retry()}</Text>
                        </Pressable>
                      </>
                    ) : currentMembers.length === 0 ? (
                      <Text style={[styles.hint, { color: c.muted }]}>{m.company_share_no_colleagues()}</Text>
                    ) : currentMembers.map((member) => {
                      const isSelf = member.account === state.profile.account;
                      const label = isSelf
                        ? `${formatMemberLabel(member.account, member.display_name)} (${m.company_member_you()})`
                        : formatMemberLabel(member.account, member.display_name);
                      const roleText = member.role === 'admin' ? m.company_role_admin() : m.company_role_member();
                      const statusText = member.online ? m.company_member_online() : m.company_member_offline();
                      return (
                        <View key={member.account} style={[styles.memberRow, { borderBottomColor: c.border }]}>
                          <View
                            style={[
                              styles.dot,
                              { backgroundColor: member.online ? theme.tokens.status.success : c.faint },
                            ]}
                          />
                          <OrgPhoto
                            server={server}
                            slug={currentOrg.slug}
                            account={member.account}
                            displayName={member.display_name}
                            avatarUrl={member.avatar_url}
                            avatarVersion={member.avatar_version}
                            size={28}
                          />
                          <View style={styles.memberInfo}>
                            <Text style={[styles.memberName, { color: c.text }]} numberOfLines={1}>{label}</Text>
                            <Text style={[styles.hint, { color: c.muted }]}>{`${roleText} · ${statusText}`}</Text>
                          </View>
                          {currentOrg.role === 'admin' && !isSelf && server ? (
                            <View style={styles.memberActions}>
                              <Pressable
                                accessibilityRole="button"
                                disabled={busy}
                                onPress={() => void runAction(async (isCurrent) => {
                                  await updateOrgMemberRole(server, currentOrg.slug, member.account, member.role === 'admin' ? 'member' : 'admin');
                                  if (isCurrent()) await load();
                                })}
                                style={styles.smallAction}
                              >
                                <Text style={[styles.smallActionText, { color: theme.tokens.accent.base }]}>
                                  {member.role === 'admin' ? m.company_demote() : m.company_promote()}
                                </Text>
                              </Pressable>
                              <Pressable
                                accessibilityRole="button"
                                disabled={busy}
                                onPress={() => void runAction(async (isCurrent) => {
                                  await removeOrgMember(server, currentOrg.slug, member.account);
                                  if (isCurrent()) await load();
                                })}
                                style={styles.smallAction}
                              >
                                <Text style={[styles.smallActionText, { color: theme.tokens.status.error }]}>
                                  {m.company_remove()}
                                </Text>
                              </Pressable>
                            </View>
                          ) : null}
                        </View>
                      );
                    })}
                    {server ? (
                      <Pressable
                        accessibilityRole="button"
                        disabled={busy}
                        onPress={() => void runAction(async (isCurrent) => {
                          await removeOrgMember(server, currentOrg.slug, state.profile.account);
                          if (isCurrent()) await load();
                        })}
                        style={[styles.outlineBtn, { borderColor: c.border }]}
                      >
                        <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.company_leave()}</Text>
                      </Pressable>
                    ) : null}
                  </View>
                </SectionCard>
              ) : null}

              {currentOrg && currentOrg.role === 'admin' && server ? (
                <SectionCard icon="Link2" title={m.company_invites_section()}>
                  <View style={styles.pad}>
                    <Text style={[styles.hint, { color: c.muted }]}>{m.company_invites_hint()}</Text>
                    <Pressable
                      accessibilityRole="button"
                      disabled={busy}
                      onPress={() => generateJoinInvite(JOIN_INVITE_DEFAULT)}
                      style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}
                    >
                      <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>{m.company_invite_generate()}</Text>
                    </Pressable>
                    <Pressable
                      accessibilityRole="button"
                      disabled={busy}
                      onPress={() => generateJoinInvite(JOIN_INVITE_PERMANENT)}
                      style={[styles.outlineBtn, { borderColor: c.border, opacity: busy ? 0.5 : 1 }]}
                    >
                      <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_invite_generate_permanent()}</Text>
                    </Pressable>
                    {!activeJoinInvites || activeJoinInvites.status === 'loading' ? (
                      <View style={styles.center}>
                        <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_loading()} />
                      </View>
                    ) : activeJoinInvites.status === 'error' ? (
                      <>
                        <Text style={[styles.body, { color: theme.tokens.status.error }]}>
                          {activeJoinInvites.error ?? m.company_load_failed({ error: '' })}
                        </Text>
                        <Pressable
                          accessibilityRole="button"
                          onPress={() => void loadJoinInvites(currentOrg.slug, serverKey)}
                          style={[styles.outlineBtn, { borderColor: c.border }]}
                        >
                          <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_retry()}</Text>
                        </Pressable>
                      </>
                    ) : activeJoinInvites.items.length === 0 ? (
                      <Text style={[styles.hint, { color: c.muted }]}>{m.company_invites_empty()}</Text>
                    ) : (
                      activeJoinInvites.items.map((inv) => (
                        <View key={inv.id} style={[styles.inviteRow, { borderColor: c.border }]}>
                          <Text style={[styles.mono, { color: c.text }]} numberOfLines={1}>{inv.url || inv.code}</Text>
                          <Text style={[styles.hint, { color: c.muted }]}>{joinInviteUsageText(inv)}</Text>
                          <View style={styles.rowBtns}>
                            <Pressable
                              accessibilityRole="button"
                              onPress={() => {
                                void Clipboard.setStringAsync(inv.url || inv.code).then(() => toast.ok(m.company_invite_copied()));
                              }}
                              style={[styles.outlineBtn, styles.flexBtn, { borderColor: c.border }]}
                            >
                              <Text style={[styles.outlineBtnText, { color: c.text }]}>{m.company_invite_copy()}</Text>
                            </Pressable>
                            <Pressable
                              accessibilityRole="button"
                              disabled={busy}
                              onPress={() => void runAction(async (isCurrent) => {
                                const slug = currentOrg.slug;
                                const key = serverKey;
                                await revokeOrgJoinInvite(server, slug, inv.id);
                                if (isCurrent() && selectedSlugRef.current === slug) await loadJoinInvites(slug, key);
                              })}
                              style={[styles.outlineBtn, styles.flexBtn, { borderColor: c.border }]}
                            >
                              <Text style={[styles.outlineBtnText, { color: theme.tokens.status.error }]}>{m.company_invite_revoke()}</Text>
                            </Pressable>
                          </View>
                        </View>
                      ))
                    )}
                  </View>
                </SectionCard>
              ) : null}
            </>
          )}

          <SectionCard icon="Plus" title={m.company_create_section()}>
            <View style={styles.pad}>
              <TextInput
                value={newName}
                onChangeText={setNewName}
                placeholder={m.company_name_placeholder()}
                placeholderTextColor={c.faint}
                editable={!busy}
                style={[styles.input, { color: c.text, borderColor: c.border, backgroundColor: c.inset }]}
              />
              <TextInput
                value={newSlug}
                onChangeText={setNewSlug}
                placeholder={m.company_slug_placeholder()}
                placeholderTextColor={c.faint}
                autoCapitalize="none"
                autoCorrect={false}
                editable={!busy}
                style={[styles.input, { color: c.text, borderColor: c.border, backgroundColor: c.inset }]}
              />
              <Text style={[styles.hint, { color: c.muted }]}>{m.company_slug_hint()}</Text>
              <Pressable
                accessibilityRole="button"
                disabled={busy}
                onPress={handleCreate}
                style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}
              >
                <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>
                  {busy ? m.company_creating() : m.company_create_btn()}
                </Text>
              </Pressable>
            </View>
          </SectionCard>

          <SectionCard icon="KeyRound" title={m.company_join_section()}>
            <View style={styles.pad}>
              <TextInput
                value={joinCode}
                onChangeText={setJoinCode}
                placeholder={m.company_join_placeholder()}
                placeholderTextColor={c.faint}
                autoCapitalize="none"
                autoCorrect={false}
                editable={!busy}
                style={[styles.input, { color: c.text, borderColor: c.border, backgroundColor: c.inset }]}
              />
              <Pressable
                accessibilityRole="button"
                disabled={busy || !joinCode.trim()}
                onPress={handleJoin}
                style={[styles.outlineBtn, { borderColor: c.border, opacity: busy || !joinCode.trim() ? 0.5 : 1 }]}
              >
                <Text style={[styles.outlineBtnText, { color: c.text }]}>
                  {busy ? m.company_joining() : m.company_join_btn()}
                </Text>
              </Pressable>
            </View>
          </SectionCard>
        </>
      )}
    </Pagina>
  );
}

const styles = StyleSheet.create((theme) => ({
  subtitle: { fontSize: theme.base.text.sm, lineHeight: 20, marginBottom: theme.base.space[3] },
  center: { paddingVertical: theme.base.space[6], alignItems: 'center' },
  pad: { padding: theme.base.space[3], gap: theme.base.space[2] },
  body: { fontSize: theme.base.text.sm, lineHeight: 20 },
  hint: { fontSize: theme.base.text.xs, lineHeight: 18 },
  mono: { fontSize: theme.base.text.xs, fontFamily: theme.base.fontMono },
  input: {
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    paddingHorizontal: theme.base.space[3],
    fontSize: theme.base.text.sm,
  },
  primaryBtn: {
    minHeight: 44,
    borderRadius: theme.base.radius.md,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[4],
  },
  primaryBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  outlineBtn: {
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    alignItems: 'center',
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[3],
  },
  outlineBtnText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], marginBottom: theme.base.space[3] },
  chip: {
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[3],
    justifyContent: 'center',
  },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  photoRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3] },
  memberRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], borderBottomWidth: StyleSheet.hairlineWidth },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  memberInfo: { flex: 1, minWidth: 0 },
  memberName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  memberActions: { flexDirection: 'row', gap: theme.base.space[2] },
  smallAction: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  smallActionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  inviteRow: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  rowBtns: { flexDirection: 'row', gap: theme.base.space[2] },
  flexBtn: { flex: 1 },
}));
