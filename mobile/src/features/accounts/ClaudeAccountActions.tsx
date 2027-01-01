import { useEffect, useRef, useState } from 'react';
import { Alert, Text, View } from 'react-native';
import { StyleSheet } from 'react-native-unistyles';
import { sairConta, apagarConta, accountHolders, accountDeletedNotice, credentialAuth, type AccountHolders, type Credencial, type Server } from '@hangar/core';
import { Pill } from '../config/PageHeader';
import { ClaudeAccountLogin, useClaudeLoginOpen, useClaudeLoginRunning } from './ClaudeAccountLogin';
import * as m from '@hangar/core/src/paraglide/messages';

// Mesmo prazo do nativo (`RENEW_DAYS`): o botão já está aqui quando a faixa da lista manda refazer o login.
const RENEW_WITHIN_S = 3 * 86400;

export type ClaudeAccountActionsProps = {
  server: Server;
  credential: Credencial;
  onChanged: () => void | Promise<void>;
};

function releaseLines(h: AccountHolders): string {
  const lines: string[] = [];
  if (h.sessoes.length) lines.push(m.contas_liberar_sessoes({ lista: h.sessoes.join(', ') }));
  if (h.processos.length) lines.push(m.contas_liberar_processos({ lista: h.processos.map(p => m.contas_liberar_processo({
    nome: p.sessao ? m.contas_liberar_processo_terminal({ sessao: p.sessao }) : p.nome ?? '?', pid: p.pid,
  })).join(', ') }));
  return lines.join('\n');
}

export function ClaudeAccountActions({ server, credential, onChanged }: ClaudeAccountActionsProps) {
  const key = JSON.stringify([server.id, server.baseUrl, server.token, credential.id]);
  const identity = useRef(key); identity.current = key;
  const generation = useRef(0);
  const locked = useRef(false);
  const changed = useRef(onChanged); changed.current = onChanged;
  const [busy, setBusy] = useState(false);
  const [login, setLogin] = useState(false);
  const [error, setError] = useState('');
  // Login deixado em curso ao sair da tela: a folha volta aberta, relendo o passo.
  const running = useClaudeLoginRunning(server, credential.nome_natural);
  // Folha da mesma tentativa já montada por outro (a criação da conta): esta linha espera ela fechar.
  const openElsewhere = useClaudeLoginOpen(server, credential.nome_natural) && !login;
  useEffect(() => {
    ++generation.current; locked.current = false;
    setBusy(false); setLogin(false); setError('');
    return () => { ++generation.current; };
  }, [key]);
  // Reaberta pela tentativa em curso, a folha fica até a pessoa fechar: o fim (conta conectada, tentativa vencida) aparece.
  useEffect(() => { if (running && !openElsewhere) setLogin(true); }, [running, openElsewhere, key]);

  const folder = credential.id.startsWith('claude:') ? credential.id.slice(7).replace(/[\\/]+$/, '').split(/[\\/]/).at(-1) : undefined;
  const expired = credential.cota?.estado === 'expirada'
    || (credential.login?.refreshExpiresAt != null && credential.login.refreshExpiresAt <= Date.now() / 1000);
  const connected = credential.login?.loggedIn === true && !expired;
  const expiring = connected && credential.login?.refreshExpiresAt != null
    && credential.login.refreshExpiresAt - Date.now() / 1000 <= RENEW_WITHIN_S;
  const removable = credential.gerenciada !== false && !credential.ativa && !credential.usos?.length && !!folder && /^\.claude-[a-z0-9][a-z0-9_-]{0,31}$/.test(folder);

  function confirm(remove: boolean) {
    if (locked.current) return;
    const target = { ...server }, account = { ...credential }, name = folder, epoch = generation.current;
    const active = () => identity.current === key && generation.current === epoch;
    let accepted = false;
    locked.current = true; setBusy(true); setError('');
    const release = () => { if (active()) { locked.current = false; setBusy(false); } };
    // `free`: segunda chamada, depois de a pessoa aceitar liberar o que prende a conta.
    async function execute(keep = true, free = false) {
      if ((accepted && !free) || !active()) return;
      accepted = true;
      let asking = false;
      try {
        if (remove) {
          if (!name) return;
          const result = await apagarConta(target, name.slice('.claude-'.length), keep, free);
          if (result.ok !== true) throw new Error(m.erro_desconhecido());
          if (!active()) return;
          Alert.alert(accountDeletedNotice(account.nome, keep, result));
        } else await sairConta(target, account.nome_natural);
        if (active()) await changed.current();
      } catch (e) {
        const holders = remove && !free ? accountHolders(e) : null;
        if (holders && active()) {
          asking = true;
          Alert.alert(m.contas_liberar_titulo({ nome: account.nome }), releaseLines(holders), [
            cancel,
            { text: m.contas_liberar_confirmar(), style: 'destructive', onPress: () => void execute(keep, true) },
          ], { cancelable: true, onDismiss: release });
          return;
        }
        if (active()) setError(e instanceof Error ? e.message : remove ? m.erro_desconhecido() : m.contas_sair_erro());
      } finally { if (!asking) release(); }
    }
    const cancel = { text: m.comum_cancelar(), style: 'cancel' as const, onPress: release };
    if (remove) Alert.alert(m.contas_apagar_pergunta({ nome: account.nome }), m.contas_apagar_opcoes_desc(), [
      cancel,
      { text: m.contas_apagar_com_conversas(), style: 'destructive', onPress: () => void execute(false) },
      { text: m.contas_apagar_juntando(), isPreferred: true, onPress: () => void execute(true) },
    ], { cancelable: true, onDismiss: () => { if (!accepted) release(); } });
    else Alert.alert(m.contas_sair(), m.contas_sair_pergunta({ nome: account.nome }), [
      cancel, { text: m.contas_sair(), style: 'destructive', onPress: () => void execute() },
    ], { cancelable: true, onDismiss: () => { if (!accepted) release(); } });
  }

  if (credential.tipo !== 'claude' || credentialAuth(credential) !== 'oauth' || credential.gerenciada === false) return null;
  return <View style={styles.root}>
    <View style={styles.actions}>
      {!connected || expiring
        ? <Pill label={expired || expiring ? m.contas_renovar_login() : m.contas_entrar()} disabled={busy} onPress={() => setLogin(true)} /> : null}
      {connected ? <Pill label={m.contas_sair()} disabled={busy} onPress={() => confirm(false)} /> : null}
      {removable ? <Pill label={m.comum_apagar()} disabled={busy} onPress={() => confirm(true)} /> : null}
    </View>
    {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
    {login ? <ClaudeAccountLogin server={server} label={credential.nome_natural} email={credential.login?.email} onComplete={onChanged} onClose={() => {
      setLogin(false);
      // Lida com a tentativa aberta, a conta vem sem estado do login: sem reler, ela pareceria desconectada.
      // A falha da releitura já aparece no topo de Contas.
      if (credential.login?.loggedIn == null) void Promise.resolve(onChanged()).catch(() => {});
    }} /> : null}
  </View>;
}
const styles = StyleSheet.create(theme => ({
  root: { gap: theme.base.space[2] },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  error: { color: theme.tokens.status.error },
}));
