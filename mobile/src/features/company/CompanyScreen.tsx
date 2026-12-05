import { useCallback, useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { useRouter } from 'expo-router';
import * as Clipboard from 'expo-clipboard';
import {
  createOrg,
  createOrgJoinInvite,
  getOrgProfile,
  joinOrg,
  listOrgJoinInvites,
  listOrgMembers,
  listOrgs,
  removeOrgMember,
  revokeOrgJoinInvite,
  updateOrgMemberRole,
  updateOrgProfile,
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
import * as m from '../../paraglide/messages';
import { formatMemberLabel, isConnectUnlinkedError, orgErrorText, suggestSlugFromName } from './helpers';

type LoadState =
  | { kind: 'loading' }
  | { kind: 'connect_off' }
  | { kind: 'error'; error: string }
  | { kind: 'ready'; profile: OrgProfile; orgs: OrgSummary[]; members: Record<string, OrgMember[]> };

export default function CompanyScreen() {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const router = useRouter();
  const ready = useServers((s) => s.ready);
  const server = useServers((s) => s.active());
  const serverKey = server ? `${server.id}@${server.baseUrl}:${server.token}` : '';

  const [state, setState] = useState<LoadState>({ kind: 'loading' });
  const [selectedSlug, setSelectedSlug] = useState<string | null>(null);
  const [joinInvites, setJoinInvites] = useState<OrgJoinInvite[]>([]);
  const [displayName, setDisplayName] = useState('');
  const [newName, setNewName] = useState('');
  const [newSlug, setNewSlug] = useState('');
  const [joinCode, setJoinCode] = useState('');
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);

  const loadJoinInvites = useCallback(async (slug: string) => {
    if (!server) return;
    try {
      const res = await listOrgJoinInvites(server, slug);
      setJoinInvites(res.invites);
    } catch {
      setJoinInvites([]);
    }
  }, [server]);

  const load = useCallback(async () => {
    if (!server) return;
    const n = ++seq.current;
    setState({ kind: 'loading' });
    try {
      const [profile, { orgs }] = await Promise.all([getOrgProfile(server), listOrgs(server)]);
      const entries = await Promise.all(
        orgs.map(async (org) => {
          try {
            const res = await listOrgMembers(server, org.slug);
            return [org.slug, res.members] as const;
          } catch {
            return [org.slug, [] as OrgMember[]] as const;
          }
        }),
      );
      if (n !== seq.current) return;
      const members = Object.fromEntries(entries);
      setDisplayName(profile.display_name ?? '');
      setState({ kind: 'ready', profile, orgs, members });
      const activeOrg = orgs.find((o) => o.slug === selectedSlug) ?? orgs[0] ?? null;
      setSelectedSlug(activeOrg?.slug ?? null);
      if (activeOrg && activeOrg.role === 'admin') {
        void loadJoinInvites(activeOrg.slug);
      } else {
        setJoinInvites([]);
      }
    } catch (err) {
      if (n !== seq.current) return;
      if (isConnectUnlinkedError(err)) {
        setState({ kind: 'connect_off' });
      } else {
        setState({ kind: 'error', error: orgErrorText(err) });
      }
    }
  }, [server, selectedSlug, loadJoinInvites]);

  useEffect(() => {
    if (ready && server) void load();
  }, [ready, serverKey]);

  const runAction = async (fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try {
      await fn();
    } catch (err) {
      toast.erro(orgErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveProfile = () => {
    if (!server) return;
    void runAction(async () => {
      const clean = displayName.trim();
      await updateOrgProfile(server, clean || null);
      haptic.success();
      toast.ok(m.company_profile_saved());
      await load();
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
    void runAction(async () => {
      const created = await createOrg(server, slug, name);
      setNewName('');
      setNewSlug('');
      setSelectedSlug(created.slug);
      haptic.success();
      await load();
    });
  };

  const handleJoin = () => {
    if (!server || !joinCode.trim()) return;
    void runAction(async () => {
      const joined = await joinOrg(server, joinCode);
      setJoinCode('');
      setSelectedSlug(joined.slug);
      haptic.success();
      await load();
    });
  };

  const currentOrg = state.kind === 'ready'
    ? (state.orgs.find((o) => o.slug === selectedSlug) ?? state.orgs[0] ?? null)
    : null;
  const currentMembers = state.kind === 'ready' && currentOrg ? (state.members[currentOrg.slug] ?? []) : [];

  return (
    <Pagina>
      <Text style={[styles.subtitle, { color: c.muted }]}>{m.company_subtitle()}</Text>

      {state.kind === 'loading' ? (
        <View style={styles.center}>
          <ActivityIndicator color={theme.tokens.accent.base} accessibilityLabel={m.company_loading()} />
        </View>
      ) : state.kind === 'connect_off' ? (
        <SectionCard title={m.company_connect_off_title()}>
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
        <SectionCard title={m.native_settings_page_company()}>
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
          <SectionCard title={m.company_profile_title()}>
            <View style={styles.pad}>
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
            <SectionCard title={m.company_empty_title()}>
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
                          setSelectedSlug(org.slug);
                          if (org.role === 'admin') void loadJoinInvites(org.slug);
                          else setJoinInvites([]);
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
                <SectionCard title={`${currentOrg.name} · ${m.company_members_title({ n: String(currentMembers.length) })}`}>
                  <View style={styles.pad}>
                    {currentMembers.map((member) => {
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
                          <View style={styles.memberInfo}>
                            <Text style={[styles.memberName, { color: c.text }]} numberOfLines={1}>{label}</Text>
                            <Text style={[styles.hint, { color: c.muted }]}>{`${roleText} · ${statusText}`}</Text>
                          </View>
                          {currentOrg.role === 'admin' && !isSelf && server ? (
                            <View style={styles.memberActions}>
                              <Pressable
                                accessibilityRole="button"
                                disabled={busy}
                                onPress={() => void runAction(async () => {
                                  await updateOrgMemberRole(server, currentOrg.slug, member.account, member.role === 'admin' ? 'member' : 'admin');
                                  await load();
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
                                onPress={() => void runAction(async () => {
                                  await removeOrgMember(server, currentOrg.slug, member.account);
                                  await load();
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
                        onPress={() => void runAction(async () => {
                          await removeOrgMember(server, currentOrg.slug, state.profile.account);
                          await load();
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
                <SectionCard title={m.company_invites_section()}>
                  <View style={styles.pad}>
                    <Text style={[styles.hint, { color: c.muted }]}>{m.company_invites_hint()}</Text>
                    <Pressable
                      accessibilityRole="button"
                      disabled={busy}
                      onPress={() => void runAction(async () => {
                        await createOrgJoinInvite(server, currentOrg.slug, { max_uses: 20, ttl_days: 7 });
                        await loadJoinInvites(currentOrg.slug);
                        haptic.success();
                      })}
                      style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base, opacity: busy ? 0.5 : 1 }]}
                    >
                      <Text style={[styles.primaryBtnText, { color: theme.tokens.text.inverse }]}>{m.company_invite_generate()}</Text>
                    </Pressable>
                    {joinInvites.length === 0 ? (
                      <Text style={[styles.hint, { color: c.muted }]}>{m.company_invites_empty()}</Text>
                    ) : (
                      joinInvites.map((inv) => (
                        <View key={inv.id} style={[styles.inviteRow, { borderColor: c.border }]}>
                          <Text style={[styles.mono, { color: c.text }]} numberOfLines={1}>{inv.url || inv.code}</Text>
                          <Text style={[styles.hint, { color: c.muted }]}>
                            {inv.max_uses > 0
                              ? m.company_invite_uses({ used: String(inv.uses), max: String(inv.max_uses) })
                              : m.company_invite_uses_unlimited({ used: String(inv.uses) })}
                          </Text>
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
                              onPress={() => void runAction(async () => {
                                await revokeOrgJoinInvite(server, currentOrg.slug, inv.id);
                                await loadJoinInvites(currentOrg.slug);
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

          <SectionCard title={m.company_create_section()}>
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

          <SectionCard title={m.company_join_section()}>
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
    minHeight: 36,
    borderWidth: 1,
    borderRadius: theme.base.radius.full,
    paddingHorizontal: theme.base.space[3],
    justifyContent: 'center',
  },
  chipText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  memberRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], paddingVertical: theme.base.space[2], borderBottomWidth: StyleSheet.hairlineWidth },
  dot: { width: 8, height: 8, borderRadius: theme.base.radius.full },
  memberInfo: { flex: 1, minWidth: 0 },
  memberName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  memberActions: { flexDirection: 'row', gap: theme.base.space[2] },
  smallAction: { minHeight: 36, justifyContent: 'center', paddingHorizontal: theme.base.space[1] },
  smallActionText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  inviteRow: { borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3], gap: theme.base.space[2] },
  rowBtns: { flexDirection: 'row', gap: theme.base.space[2] },
  flexBtn: { flex: 1 },
}));
