import { useCallback, useEffect, useRef, useState } from 'react';
import { Alert, AppState } from 'react-native';
import { Stack } from 'expo-router';
import { findOwnerServer, getVaultStatus, listVaultEntries, listVaultPeers, putVaultConfig, type Server, type VaultEntry, type VaultPeer, type VaultState, type VaultStatus } from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { keptClear, keptGet, keptSet, keptTurn, serverScope, useKept, useKeptPage } from '../../src/features/config/keptState';
import { MachineGroup, MachineHelp, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { VaultEntrySheet } from '../../src/features/vault/VaultEntrySheet';
import { VaultPeerSheet } from '../../src/features/vault/VaultPeerSheet';
import { VaultRecoverySheet, VaultRestoreSheet } from '../../src/features/vault/VaultBackupSheets';
import { vaultErrorText } from '../../src/features/vault/errors';
import { useServers } from '../../src/stores/servers';
import { toast } from '../../src/ui/Toast';
import { haptic } from '../../src/ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

const STATE: Record<VaultState, () => string> = {
  open: m.vault_app_state_open,
  locked: m.vault_app_state_locked,
  absent: m.vault_app_state_absent,
  offline: m.vault_app_state_offline,
  key_lost: m.vault_app_state_key_lost,
  unavailable: m.vault_err_chaveiro_indisponivel,
};

type Sheet = 'owner' | 'backup' | 'recovery' | 'restore';
// Cada abertura da página ganha um número; a leitura que termina confirma a dona para a abertura em vigor.
let openings = 0;

const host = (url?: string) => {
  if (!url) return '';
  try { return new URL(url).host || url; } catch { return url; }
};

export default function Cofre() {
  const server = useServers((s) => s.active());
  // Restaurar, trocar a dona e gravar a senha de recuperação seguem com a tela fechada; o resultado e o erro
  // ficam com o servidor. A folha aberta também, para o andamento dela aparecer ao voltar.
  const k = useKeptPage('vault', server ? serverScope(server) : '');
  const [status, setStatus] = useKept<VaultStatus | null>(k('status'), null);
  const [entries, setEntries] = useKept<VaultEntry[] | null>(k('entries'), null);
  const [loading, setLoading] = useKept(k('loading'), false);
  const [error, setError] = useKept(k('error'), '');
  // Falha de ação, à parte da leitura: reler ao voltar não a apaga.
  const [actionError, setActionError] = useKept(k('actionError'), '');
  const [busy, setBusy] = useKept(k('busy'), false);
  const [editing, setEditing] = useKept<VaultEntry | 'new' | null>(k('editing'), null);
  const entryKey = (entry: VaultEntry | 'new' | null) => k(`entry:${entry === 'new' ? '' : entry?.id ?? ''}`);
  const closeEditor = (key: string) => {
    if (!keptGet(`${key}:busy`, false)) keptClear(`${key}:`);
    if (entryKey(keptGet(k('editing'), null)) === key) setEditing(null);
  };
  const [sheet, setSheet] = useKept<Sheet | null>(k('sheet'), null);
  const sheetKey: Record<Sheet, string> = { owner: k('ownerSheet'), backup: k('backupSheet'), recovery: k('recovery'), restore: k('restore') };
  // Fechar sem nada em curso faz a folha abrir limpa da próxima vez; o pedido que termina com outra folha aberta não
  // fecha a outra.
  const closeSheet = (kind: Sheet) => {
    if (!keptGet(`${sheetKey[kind]}:busy`, false)) keptClear(`${sheetKey[kind]}:`);
    if (keptGet(k('sheet'), null) === kind) setSheet(null);
  };
  // Quem recebe gravar, revelar e apagar: a própria máquina na dona, o servidor salvo da dona na remota.
  const [writer, setWriter] = useKept<Server | null>(k('writer'), null);
  // A dona guardada pode ter mudado com a tela fechada: gravar, revelar e apagar esperam a leitura desta abertura.
  // A confirmação fica com o servidor, para a leitura pedida por uma gravação de antes da saída valer na volta.
  const [opening] = useState(() => ++openings);
  const [checkedOpening, setCheckedOpening] = useKept(k('checkedOpening'), 0);
  const writerChecked = checkedOpening === opening;
  const writable = writerChecked ? writer : null;
  const [ownerLookupError, setOwnerLookupError] = useKept(k('ownerLookupError'), '');
  // A lista republica o objeto do servidor sem mudar nada; `k` só muda com o servidor, e recarregar por isso
  // fecharia o formulário aberto.
  const serverRef = useRef(server);
  serverRef.current = server;

  const load = useCallback(() => {
    const now = keptTurn(k('load'));
    const current = serverRef.current;
    if (!current) return;
    setLoading(true);
    setError('');
    void (async () => {
      try {
        const next = await getVaultStatus(current);
        // Servidor antigo sem `owner_url`: o endereço sai dos peers. Falha aqui deixa a página só de leitura, dizendo por quê.
        const needPeers = next.role === 'remote' && !next.owner_url && !!next.owner;
        let lookupError = '';
        const [list, peers] = await Promise.all([
          next.state === 'open' && next.role !== 'none' ? listVaultEntries(current) : null,
          needPeers ? listVaultPeers(current).catch((e: unknown): VaultPeer[] => { lookupError = vaultErrorText(e); return []; }) : ([] as VaultPeer[]),
        ]);
        const ownerUrl = next.owner_url ?? peers.find((p) => p.id === next.owner)?.base_url;
        const owner = next.role === 'owner' ? current
          : next.role === 'remote' && ownerUrl ? findOwnerServer(ownerUrl, useServers.getState().servers) : null;
        if (!now()) return;
        setStatus(next);
        setEntries(list);
        // Falha ao reler os peers não fecha o formulário aberto, desde que a dona seja a mesma.
        const sameOwner = keptGet<string | undefined>(k('writerOwner'), undefined) === next.owner;
        keptSet(k('writerOwner'), next.owner ?? undefined);
        // Relida da lista: token ou endereço trocados não ficam presos no objeto antigo.
        setWriter((known) => owner ?? (lookupError && sameOwner && known
          ? useServers.getState().servers.find((s) => s.id === known.id && !s.invite && !s.disabled) ?? null : null));
        setOwnerLookupError(lookupError);
        setCheckedOpening(keptGet(k('opening'), 0));
      } catch (e) {
        if (now()) setError(vaultErrorText(e));
      } finally {
        if (now()) setLoading(false);
      }
    })();
  }, [k]);

  useEffect(() => { keptSet(k('opening'), opening); }, [k, opening]);

  // Relê por baixo do que está na tela, sem apagar o resultado da última ação.
  useEffect(() => {
    load();
  }, [load, server?.id, server?.baseUrl, server?.token]);

  // A rota fica montada no fundo: ao voltar, status e senhas podem ter mudado em outro aparelho.
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => { if (state === 'active') load(); });
    return () => sub.remove();
  }, [load]);

  const becomeOwner = () => {
    if (!server) return;
    Alert.alert(m.vault_app_owner_self_confirm({ server: server.label }), m.vault_app_owner_self_confirm_body(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.vault_app_owner_self(), onPress: () => {
        setBusy(true);
        setActionError('');
        putVaultConfig(server, { owner: 'self' })
          .then(() => { toast.ok(m.vault_app_owner_saved()); load(); })
          .catch((e: unknown) => { setActionError(vaultErrorText(e)); haptic.error(); })
          .finally(() => setBusy(false));
      } },
    ]);
  };

  const state = status?.state;
  const backup = status?.backup;
  // Restaurar só nesta máquina: sem cofre ainda, dona aberta sem nenhuma senha, ou dona com a chave perdida
  // (o servidor põe o arquivo velho de lado e cria chave nova).
  const canRestore = !!status && (status.role === 'none'
    || (status.role === 'owner' && (state === 'key_lost' || status.unreadable || (state === 'open' && entries?.length === 0))));
  return (
    <Pagina>
      <Stack.Screen options={{ title: m.vault_app_title() }} />
      {!server ? <InfoNotice text={m.vault_app_no_server()} />
        : !status && loading ? <InfoNotice text={m.vault_app_loading()} />
        : !status && error ? <>
          <Notice text={error} error />
          <MachineGroup><MachineRow title={m.vault_app_retry()} action onPress={load} /></MachineGroup>
        </>
        : status ? <>
          <MachineHelp>{m.vault_app_where()}</MachineHelp>
          <MachineGroup>
            {status.role === 'owner' ? <MachineRow title={m.vault_app_owner_self()} value={state ? STATE[state]() : undefined}
              valueTone={state === 'open' ? 'success' : 'error'} />
              : status.role === 'remote' ? <>
                <MachineRow title={m.vault_app_owner_is({ owner: status.owner ?? '?' })} value={state ? STATE[state]() : undefined}
                  valueTone={state === 'open' ? 'success' : 'error'} />
                <MachineRow title={m.vault_app_owner_change()} disabled={busy} onPress={() => setSheet('owner')} />
                {/* Dona que não guarda cofre não tem senhas a perder: criar aqui é a saída. */}
                {state === 'absent' ? <MachineRow title={m.vault_app_owner_self()} description={m.vault_app_owner_self_help()}
                  action disabled={busy} onPress={becomeOwner} /> : null}
              </>
              : <>
                <MachineRow title={m.vault_app_owner_self()} description={m.vault_app_owner_self_help()} action disabled={busy} onPress={becomeOwner} />
                <MachineRow title={m.vault_app_owner_other()} disabled={busy} onPress={() => setSheet('owner')} />
              </>}
          </MachineGroup>
          {status.role === 'none' ? <InfoNotice text={m.vault_app_none_help()} />
            : state === 'locked' ? <InfoNotice text={m.vault_app_locked_help()} />
            : state === 'key_lost' ? <Notice text={m.vault_app_key_lost_help()} error />
            : state === 'unavailable' ? <Notice text={status.detail ?? m.vault_err_chaveiro_indisponivel()} error />
            : state === 'offline' ? <Notice text={status.detail ? `${m.vault_app_offline_help()} ${status.detail}` : m.vault_app_offline_help()} error />
            : state === 'absent' ? <InfoNotice text={status.detail ?? m.vault_app_absent_help()} />
            : null}
          <Notice text={error} error />
          <Notice text={actionError} error />
          {state === 'open' && status.role !== 'none' ? <>
            <MachineHelp>{m.vault_app_entries()}</MachineHelp>
            {entries && entries.length === 0 ? <InfoNotice text={m.vault_app_empty()} /> : null}
            {entries?.length ? <MachineGroup>
              {entries.map((e) => <MachineRow key={e.id} title={e.name}
                description={[e.username, host(e.url)].filter(Boolean).join(' · ') || undefined}
                value={e.policy === 'free' ? m.vault_app_policy_free() : m.vault_app_policy_ask()}
                onPress={writable ? () => setEditing(e) : undefined} />)}
            </MachineGroup> : null}
            {writerChecked && !writer ? ownerLookupError ? <Notice text={m.vault_app_read_only_failed({ error: ownerLookupError })} error />
              : <InfoNotice text={m.vault_app_read_only({ owner: status.owner ?? '?' })} /> : null}
            <MachineGroup>
              {writable ? <MachineRow title={m.vault_app_add()} action onPress={() => setEditing('new')} /> : null}
              <MachineRow title={m.vault_app_retry()} disabled={loading} onPress={load} />
            </MachineGroup>
          </> : <MachineGroup><MachineRow title={m.vault_app_retry()} disabled={loading} onPress={load} /></MachineGroup>}
          {status.role === 'owner' ? <>
            <MachineHelp>{m.vault_app_backup()}</MachineHelp>
            <MachineGroup>
              <MachineRow title={m.vault_app_backup_peer()} value={backup?.peer ?? m.vault_app_backup_none()}
                disabled={busy} onPress={() => setSheet('backup')} />
              <MachineRow title={m.vault_app_recovery_title()} description={m.vault_app_recovery_help()}
                disabled={busy} onPress={() => setSheet('recovery')} />
              {backup ? <MachineRow title={m.vault_app_backup_last()}
                value={backup.last_ok_at ? new Date(backup.last_ok_at * 1000).toLocaleString() : m.vault_app_backup_never()}
                valueTone={backup.last_error ? 'error' : backup.last_ok_at ? 'success' : undefined} /> : null}
            </MachineGroup>
            {backup?.last_error ? <Notice text={m.vault_app_backup_error({ error: backup.last_error })} error /> : null}
          </> : null}
          {canRestore ? <MachineGroup>
            <MachineRow title={m.vault_app_restore()} description={m.vault_app_restore_row_help()} disabled={busy} onPress={() => setSheet('restore')} />
          </MachineGroup> : null}
        </> : null}
      {writable && editing ? <VaultEntrySheet server={writable} keep={entryKey(editing)} entry={editing === 'new' ? null : editing}
        onClose={() => closeEditor(entryKey(editing))} onChanged={load} /> : null}
      {server && sheet === 'owner' ? <VaultPeerSheet server={server} keep={sheetKey.owner} title={m.vault_app_owner_choose()}
        help={m.vault_app_owner_choose_help({ server: server.label })} current={status?.owner}
        noneLabel={status?.role === 'remote' ? m.vault_app_owner_none() : undefined}
        onPick={async (id) => { await putVaultConfig(server, { owner: id }); toast.ok(m.vault_app_owner_saved()); load(); }}
        onClose={() => closeSheet('owner')} /> : null}
      {server && sheet === 'backup' ? <VaultPeerSheet server={server} keep={sheetKey.backup} title={m.vault_app_backup_peer()}
        help={m.vault_app_backup_peer_help()} current={backup?.peer ?? null} noneLabel={m.vault_app_backup_none()}
        onPick={async (id) => { await putVaultConfig(server, { backup_peer: id }); toast.ok(m.vault_app_backup_saved()); load(); }}
        onClose={() => closeSheet('backup')} /> : null}
      {server && sheet === 'recovery' ? <VaultRecoverySheet server={server} keep={sheetKey.recovery} onClose={() => closeSheet('recovery')} onChanged={load} /> : null}
      {server && sheet === 'restore' ? <VaultRestoreSheet server={server} keep={sheetKey.restore} onClose={() => closeSheet('restore')} onChanged={load} /> : null}
    </Pagina>
  );
}
