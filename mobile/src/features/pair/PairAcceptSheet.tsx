import { useEffect, useRef, useState } from 'react';
import { ActivityIndicator, Pressable, Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { acceptPair, isReachRefusal, parsePairLink, type AggSession, type PairAccepted, type PairLevel, type Server } from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { SheetBody } from '../../ui/SheetBody';
import { Icon } from '../../ui/Icon';
import { toast } from '../../ui/Toast';
import { superficie } from '../../theme/superficie';
import { LevelChoice } from './PairInviteSheet';
import * as m from '@hangar/core/src/paraglide/messages';

export interface PairAcceptTarget { server: Server; name: string | null; sessions: AggSession[] }

const mensagemDe = (e: unknown) => (e instanceof Error ? e.message : String(e));

// Colar o link /par/ que a outra pessoa mandou. Sem sessão escolhida (Máquinas), pergunta qual;
// o nível é o que quem convidou terá aqui, e a resposta diz o que esta pessoa recebeu lá.
export function PairAcceptSheet({ target, onClose }: { target: PairAcceptTarget | null; onClose: () => void }) {
  const { theme } = useUnistyles();
  const [link, setLink] = useState('');
  const [escolhida, setEscolhida] = useState<string | null>(null);
  const [level, setLevel] = useState<PairLevel>('view');
  const [busy, setBusy] = useState(false);
  const [erro, setErro] = useState('');
  // O endereço daqui não abriu de fora: o convite continua valendo e o botão oferece tentar de novo.
  const [reach, setReach] = useState(false);
  const [feito, setFeito] = useState<PairAccepted | null>(null);
  // Cada abertura (e a desmontagem) vira a época: resposta de tentativa de outra época não mexe no formulário e chega como aviso.
  const epoca = useRef(0);
  // O que a folha mostra enquanto desce, já sem `target`.
  const last = useRef(target);
  if (target) last.current = target;
  const shown = last.current;

  useEffect(() => {
    // Fechar não limpa: a folha desce com o que mostrava, e a próxima abertura zera.
    if (!target) return;
    epoca.current += 1;
    setLink('');
    setEscolhida(target?.name ?? null);
    setLevel('view');
    setBusy(false);
    setErro('');
    setReach(false);
    setFeito(null);
    return () => { epoca.current += 1; };
    // A lista de sessões muda a cada atualização: só abrir (ou trocar de sessão/máquina) zera o formulário.
  }, [!!target, target?.server.id, target?.name]);

  const vivas = (shown?.sessions ?? []).filter((s) => s.state !== 'dead' && !s.outside);
  const sessao = escolhida ? vivas.find((s) => s.name === escolhida) ?? null : null;
  const valido = parsePairLink(link) !== null;
  const torto = link.trim() !== '' && !valido;
  const pode = !!target && !!escolhida && valido && !busy;

  const aceitar = async () => {
    if (!pode || !target || !escolhida) return;
    const minha = epoca.current;
    setBusy(true);
    setErro('');
    setReach(false);
    try {
      const r = await acceptPair(escolhida, link, level, target.server);
      if (minha === epoca.current) setFeito(r);
      else toast.ok(m.native_par_aceito({ dono: r.owner, sessao: r.session }));
    } catch (e) {
      if (minha === epoca.current) { setErro(mensagemDe(e)); setReach(isReachRefusal(e)); }
      else toast.erro(mensagemDe(e));
    } finally {
      if (minha === epoca.current) setBusy(false);
    }
  };

  const texto = (t: string, cor = theme.tokens.text.secondary, alerta = false) => (
    <Text style={[styles.dica, { color: cor }]} accessibilityRole={alerta ? 'alert' : undefined} selectable={alerta}>{t}</Text>
  );

  let corpo;
  let footer;
  if (feito) {
    corpo = (
      <>
        {texto(m.native_par_aceito({ dono: feito.owner, sessao: feito.session }), theme.tokens.text.primary)}
        {texto(feito.level === 'full' ? m.pair_level_received_full({ dono: feito.owner }) : m.pair_level_received_view({ dono: feito.owner }))}
        {texto(m.pair_not_transitive(), theme.tokens.text.muted)}
        <Pressable onPress={onClose} style={styles.botao} accessibilityRole="button" accessibilityLabel={m.sessao_fechar()}>
          <Text style={[styles.botaoTxt, { color: theme.tokens.accent.base }]}>{m.sessao_fechar()}</Text>
        </Pressable>
      </>
    );
  } else {
    corpo = (
      <>
        {texto(m.native_par_aceitar_ajuda())}
        <TextInput
          value={link}
          onChangeText={setLink}
          placeholder={m.native_par_placeholder()}
          placeholderTextColor={theme.tokens.text.muted}
          autoCapitalize="none"
          autoCorrect={false}
          keyboardType="url"
          accessibilityLabel={m.native_par_campo_aria()}
          style={[styles.campo, { color: theme.tokens.text.primary, backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}
        />
        {torto ? texto(m.erro_par_link_invalido(), theme.tokens.status.error, true) : null}
        {shown?.name ? null : (
          <>
            <Text style={[styles.secao, { color: theme.tokens.text.secondary }]}>{m.native_par_qual_sessao()}</Text>
            {vivas.length === 0 ? texto(m.native_par_sem_sessao(), theme.tokens.text.muted) : (
              <View style={styles.lista} accessibilityRole="radiogroup">
                {vivas.map((s) => {
                  const on = s.name === escolhida;
                  return (
                    <Pressable key={s.name} onPress={() => setEscolhida(s.name)} style={styles.item}
                      accessibilityRole="radio" accessibilityLabel={s.name} accessibilityState={{ checked: on }}>
                      <Icon name={on ? 'CircleCheck' : 'Circle'} size={18} color={on ? theme.tokens.accent.base : theme.tokens.text.muted} />
                      <Text style={[styles.nome, { color: theme.tokens.text.primary }]} numberOfLines={1}>{s.name}</Text>
                    </Pressable>
                  );
                })}
              </View>
            )}
          </>
        )}
        <Text style={[styles.secao, { color: theme.tokens.text.secondary }]}>{m.pair_level_title()}</Text>
        <LevelChoice level={level} onChange={setLevel} opens={escolhida ? [escolhida, ...(sessao?.pair_peers ?? []).filter((p) => !p.includes('::'))] : []} disabled={busy} />
      </>
    );
    // Preso embaixo: com muitas sessões abertas, o botão no fim da lista ficava fora da tela.
    footer = (
      <>
        {busy ? texto(m.pair_accept_checking()) : null}
        {erro ? texto(erro, theme.tokens.status.error, true) : null}
        <Pressable onPress={() => void aceitar()} disabled={!pode} accessibilityRole="button" accessibilityLabel={m.native_par_aceitar()}
          style={[styles.botao, { backgroundColor: theme.tokens.accent.base }, !pode && { opacity: 0.5 }]}>
          {busy ? <ActivityIndicator color={theme.tokens.text.inverse} /> : null}
          <Text style={[styles.botaoTxt, { color: theme.tokens.text.inverse }]}>{busy ? m.pair_accept_preparing() : reach ? m.share_reach_retry() : m.native_par_aceitar()}</Text>
        </Pressable>
      </>
    );
  }

  return (
    <Sheet open={!!target} onDismiss={onClose}>
      <SheetBody key={feito ? 'done' : 'form'} tall={!feito} footer={footer}>
        <Text style={[styles.titulo, { color: theme.tokens.text.primary }]} accessibilityRole="header">
          {shown?.name ? m.native_par_titulo_sessao({ sessao: shown.name }) : m.native_par_titulo()}
        </Text>
        {corpo}
      </SheetBody>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  titulo: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
  secao: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  dica: { fontSize: theme.base.text.sm, lineHeight: 20 },
  campo: { minHeight: 44, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3], fontSize: theme.base.text.base },
  lista: { gap: theme.base.space[0.5] },
  item: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 44, paddingHorizontal: theme.base.space[2] },
  nome: { flex: 1, fontSize: theme.base.text.base },
  botao: { flexDirection: 'row', gap: theme.base.space[2], minHeight: 44, alignItems: 'center', justifyContent: 'center', borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[4] },
  botaoTxt: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
}));
