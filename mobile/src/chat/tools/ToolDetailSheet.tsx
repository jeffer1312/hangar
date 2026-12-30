import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Animated from 'react-native-reanimated';
import * as Clipboard from 'expo-clipboard';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import {
  errorText, getBashOutput, memoryPlaceName, memoryPlaces, memoryProjectFor, projectPlace, qualifiedMemoryId, toolPhase, type ChatEvent,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { memoryServerNow, useMemoryServer } from '../../features/privateMemory/useMemoryPage';
import { Sheet, type SheetRef } from '../../ui/Sheet';
import { Icon, type IconName } from '../../ui/Icon';
import { usePressScale } from '../../ui/pressScale';
import { toast } from '../../ui/Toast';
import { useServers } from '../../stores/servers';
import { ToolGlyph } from './ToolGlyph';
import { Kicker } from './ToolSheetParts';
import { RawBody, SheetBody, sheetLabel, sheetModel, type SheetNoteRef } from './ToolSheetBodies';
import { CutCall } from './CutCall';
import { isCut } from './workDetail';

export interface ToolDetailHandle { abrir: (use: ChatEvent) => void }

// Folha de leitura de UMA chamada (mock leitura-v7): o rótulo da família, um cartão na forma da
// ferramenta e a barra fixa embaixo (ação principal, Copiar, Bruto). "Bruto" volta à entrada e à
// saída cruas.
//
// Guarda só o `use`: o resultado é lido de `resultOf` a cada render, senão uma chamada aberta
// enquanto rodava ficava presa em "rodando" mesmo depois de o resultado chegar pelo SSE. `callOf` faz o mesmo
// com a chamada: a que veio cortada é trocada pela inteira com a folha aberta.
//
// A ScrollView é a DONA da rolagem, e o `scrollable` da sheet a adota: no Android o true-sheet
// PROCURA uma ScrollView descendente pra fixar (TrueSheetContentView.findScrollView) — sem ela o
// flag não faz nada e o conteúdo longo não rola. A barra fica fora dela, presa embaixo.
// `sessionName` liga a saída ao vivo do comando que ainda roda (sem ele, só o comando).
export const ToolDetailSheet = forwardRef<ToolDetailHandle, { resultOf: (use: ChatEvent) => ChatEvent | null; callOf?: (use: ChatEvent) => ChatEvent; sessionName?: string; serverId?: string; cwd?: string }>(
  function ToolDetailSheet({ resultOf, callOf, sessionName, serverId, cwd }, ref) {
    const { theme } = useUnistyles();
    const router = useRouter();
    const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
    const memoryServer = useMemoryServer();
    const sheet = useRef<SheetRef>(null);
    const [opened, setOpened] = useState<ChatEvent | null>(null);
    const [aberto, setAberto] = useState(false);
    const [saidaViva, setSaidaViva] = useState<string | null>(null);
    const [erroVivo, setErroVivo] = useState<string | null>(null);
    const [raw, setRaw] = useState(false);
    const [full, setFull] = useState(false);
    // Identidade da abertura de nota: fechar a folha à mão, abrir outra chamada ou desmontar invalida a
    // que ainda espera o servidor, para ela não navegar depois. `closing` marca o fechamento que a
    // própria abertura pediu, que não a invalida.
    const op = useRef(0);
    const closing = useRef<number | null>(null);
    useEffect(() => () => { op.current += 1; }, []);
    useImperativeHandle(ref, () => ({
      abrir: (ev) => {
        op.current += 1;
        setOpened(ev);
        setSaidaViva(null);
        setErroVivo(null);
        setRaw(false);
        setFull(false);
        setAberto(true);
        // present() rejeita quando a view nunca montou; sem o catch o toque no card não faz nada e
        // não diz por quê.
        sheet.current?.present().catch((e: unknown) => {
          console.error('ToolDetailSheet: present() falhou', e);
          setAberto(false);
          toast.erro(m.erro_desconhecido());
        });
      },
    }), []);
    const use = opened && (callOf?.(opened) ?? opened);
    const result = use ? resultOf(use) : null;
    const fase = toolPhase(result);
    const cut = !!use && isCut(use, result);
    const model = useMemo(() => (use && !cut ? sheetModel(use, result, fase) : null), [use, result, fase, cut]);
    // A revisão da nota que o memory_save gravou: acima de 1, o rótulo mostra o ícone de atualizar.
    const savedRevision = model?.kind === 'memory' && model.view.verb === 'save' ? model.view.note.revision : null;
    const comando = use && typeof use.tool_input?.['command'] === 'string' ? String(use.tool_input['command']) : null;
    // Saída parcial do Bash que ainda roda, lida a cada 2 s só com a folha aberta. A próxima leitura
    // espera a anterior voltar: backend lento não empilha pedidos.
    const pendente = fase === 'pending';
    useEffect(() => {
      if (!aberto || !pendente || !comando || !sessionName) return;
      setSaidaViva(null);
      setErroVivo(null);
      if (!server) { setErroVivo(m.chat_servidor_removido()); return; }
      let vivo = true;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const ler = async () => {
        try {
          const t = await getBashOutput(sessionName, comando, server);
          if (vivo) setSaidaViva(t);
        } catch (e) {
          // 401/404 não se curam sozinhos: repetir a cada 2 s só enchia o log. Para e diz na folha.
          console.warn('ToolDetailSheet: saída ao vivo falhou', e);
          if (vivo) setErroVivo(e instanceof Error ? e.message : String(e));
          return;
        }
        if (vivo) timer = setTimeout(ler, 2000);
      };
      void ler();
      return () => { vivo = false; clearTimeout(timer); };
    }, [aberto, pendente, comando, sessionName, serverId, server]);

    // A Memória do app lê o servidor ativo: nota de outro servidor abriria a errada. Ele é conferido de
    // novo depois das esperas, e a rota da nota leva o servidor para ela não ler outro ao montar. Sem
    // servidor nenhum, o botão já vem desligado.
    const openNote = useCallback(async ({ id, layer, project: own }: SheetNoteRef) => {
      if (!server) return;
      if (memoryServer?.id !== server.id) { toast.erro(m.mobile_tool_sheet_memory_other_server()); return; }
      const mine = ++op.current;
      const go = async (route: Parameters<typeof router.push>[0]) => {
        if (mine !== op.current) return;
        if (memoryServerNow()?.id !== server.id) { toast.erro(m.mobile_tool_sheet_memory_other_server()); return; }
        closing.current = mine;
        await sheet.current?.dismiss().catch(() => {});
        closing.current = null;
        if (mine === op.current) router.push(route);
      };
      let params: Record<string, string>;
      if (layer === 'pessoal' || layer === 'conhecimento') params = { place: layer, id: qualifiedMemoryId(id, layer), name: memoryPlaceName(layer) };
      else if (own) {
        // O servidor disse o projeto da nota: abre esse, mesmo que a pasta da sessão seja de outro. A pasta
        // dos .md só deixa o caminho do arquivo relativo; sem ela a nota abre igual.
        let dir: string | undefined;
        try {
          dir = (await memoryPlaces(server)).projects.find((p) => p.id === own.id)?.dir;
        } catch (e) {
          console.warn('ToolDetailSheet: note project folder not read', e);
        }
        params = { place: projectPlace(own.id), id, name: own.label, ...(dir ? { dir } : {}) };
      } else {
        try {
          const project = memoryProjectFor((await memoryPlaces(server)).projects, cwd);
          if (!project) {
            if (mine !== op.current) return;
            toast.aviso(m.mobile_tool_sheet_project_not_found());
            await go('/config/memoria' as never);
            return;
          }
          params = { place: projectPlace(project.id), id, name: project.label, dir: project.dir };
        } catch (e) {
          if (mine === op.current) toast.erro(errorText(e));
          return;
        }
      }
      await go({ pathname: '/config/memoria-note', params: { ...params, server: server.id } } as never);
    }, [server, memoryServer, cwd, router]);

    const copy = () => {
      if (!use || !model) return;
      // Comando que ainda roda: copia a saída ao vivo que a folha mostra, não só o comando.
      const live = fase === 'pending' ? saidaViva : null;
      const text = raw ? [JSON.stringify(use.tool_input ?? {}, null, 2), result?.result ?? live ?? ''].filter(Boolean).join('\n\n') : live || model.copyText;
      // O toast.ok já dá o toque leve de sucesso no iOS.
      Clipboard.setStringAsync(text).then(() => toast.ok(m.mobile_tool_sheet_copied()), (e: unknown) => {
        console.warn('ToolDetailSheet: copy failed', e);
        toast.erro(errorText(e));
      });
    };
    const primary = !model || raw ? null
      : model.note ? { label: m.mobile_tool_sheet_open_memory(), icon: 'SquareArrowOutUpRight' as IconName, onPress: () => void openNote(model.note!), disabled: !server }
        : model.longOutput && !full ? { label: m.mobile_tool_sheet_full_output(), icon: 'ChevronsDown' as IconName, onPress: () => setFull(true) }
          : null;
    const input = use && model ? {
      use, result, phase: fase, cwd, live: { text: saidaViva, error: erroVivo }, full, onFull: () => setFull(true),
      onOpenNote: server ? (note: SheetNoteRef) => void openNote(note) : undefined,
    } : null;
    return (
      <Sheet ref={sheet} sizes={['medium', 'large']} scrollable onDismiss={() => {
        setAberto(false);
        if (closing.current !== op.current) op.current += 1;
      }}>
        {use ? (
          <View style={styles.body}>
            <ScrollView style={styles.scroll} contentContainerStyle={styles.content}>
              <Kicker glyph={<ToolGlyph name={use.tool_name} revision={savedRevision} size={15} color={theme.tokens.accent.base} />}
                label={model?.label ?? sheetLabel(use.tool_name)} detail={model?.detail} />
              {!model || !input ? <CutCall use={use} /> : raw ? <RawBody {...input} /> : <SheetBody model={model} {...input} />}
            </ScrollView>
            {model ? <View style={styles.bar}>
              {primary ? <BarButton primary label={primary.label} icon={primary.icon} onPress={primary.onPress} disabled={'disabled' in primary && primary.disabled} /> : null}
              <BarButton label={m.mobile_tool_sheet_copy()} icon="Copy" onPress={copy} />
              <BarButton label={raw ? m.mobile_tool_sheet_formatted() : m.mobile_tool_sheet_raw()} icon="Code" selected={raw} onPress={() => setRaw((v) => !v)} />
            </View> : null}
          </View>
        ) : null}
      </Sheet>
    );
  },
);

/** Botão da barra: encolhe a 0,96 ao apertar; com movimento reduzido, não mexe. */
function BarButton({ label, icon, onPress, primary, selected, disabled }: {
  label: string; icon: IconName; onPress: () => void; primary?: boolean; selected?: boolean; disabled?: boolean;
}) {
  const { theme } = useUnistyles();
  const press = usePressScale();
  const ink = theme.tokens.text.primary;
  // `selected` só existe no botão que alterna (Bruto): nos outros, o leitor de tela não anuncia estado.
  const state = selected === undefined && !disabled ? undefined : { ...(selected === undefined ? {} : { selected }), ...(disabled ? { disabled } : {}) };
  return (
    <Pressable onPress={onPress} disabled={disabled} accessibilityRole="button" accessibilityLabel={label} accessibilityState={state}
      onPressIn={press.onPressIn} onPressOut={press.onPressOut} style={[styles.slot, primary && styles.primary, disabled && styles.disabled]}>
      <Animated.View style={[styles.button, { backgroundColor: primary || selected ? theme.tokens.border.default : theme.tokens.fillSubtle }, press.style]}>
        <Icon name={icon} size={15} color={primary ? ink : theme.tokens.text.secondary} />
        <Text style={[styles.buttonText, { color: primary ? ink : theme.tokens.text.secondary }]} numberOfLines={1}>{label}</Text>
      </Animated.View>
    </Pressable>
  );
}

const styles = StyleSheet.create((theme) => ({
  // A altura vem do detent da sheet; sem o flex a ScrollView cresce com o conteúdo e a saída de um
  // comando longo escorre pra fora da sheet em vez de rolar dentro dela.
  body: { flex: 1 },
  scroll: { flex: 1 },
  content: { paddingHorizontal: theme.base.space[5], paddingTop: theme.base.space[1], paddingBottom: theme.base.space[4], gap: theme.base.space[3] },
  bar: { flexDirection: 'row', gap: theme.base.space[1.5], paddingHorizontal: theme.base.space[3], paddingTop: theme.base.space[2], paddingBottom: theme.base.space[5] },
  slot: { flex: 1 },
  button: { flexDirection: 'row', alignItems: 'center', justifyContent: 'center', gap: theme.base.space[1.5], minHeight: 44, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[2] },
  primary: { flex: 1.6 },
  disabled: { opacity: 0.45 },
  buttonText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium, flexShrink: 1 },
}));
