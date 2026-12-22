import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Platform, RefreshControl, type LayoutChangeEvent, type ScrollView } from 'react-native';
import { Stack } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { useUnistyles } from 'react-native-unistyles';
import {
  agentMcpAgents,
  copyIntegrationHere,
  copyResultOk,
  copyResultText,
  createIntegration,
  googleCardPresets,
  googleOwnPresets,
  groupIntegrations,
  hangarAppIntegrationInput,
  integrationNeedsAttention,
  keepSameAgentMcpScan,
  listAgentMcpServers,
  listCatalog,
  listIntegrations,
  listRemoteIntegrations,
  presetGroup,
  registrarDiag,
  setRemoteHidden,
  suggestIntegrationId,
  supportsIntegrationOAuth,
  type AgentMcpAgent,
  type AgentMcpScan,
  type AgentMcpServer,
  type IntegrationPreset,
  type IntegrationView,
  type RemoteIntegration,
  type RemoteMachine,
} from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { keptClear, keptGet, keptSet, keptTurn, serverScope, useKept, useKeptPage } from '../../src/features/config/keptState';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { MachineGroup, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { IntegrationDetailSheet } from '../../src/features/integrations/IntegrationSheets';
import { IntegrationEditorSheet } from '../../src/features/integrations/IntegrationEditorSheet';
import { OwnProjectSheet } from '../../src/features/integrations/OwnProjectSheet';
import { CopyToSheet } from '../../src/features/integrations/CopyToSheet';
import { RemoteSection, remoteKey } from '../../src/features/integrations/RemoteMachines';
import { SectionHead } from '../../src/features/integrations/IntegrationPageParts';
import {
  AttentionBanner,
  CatalogSection,
  CustomFooter,
  FoundSection,
  GoogleCard,
  HowItWorks,
  IntegrationsHero,
  MineList,
} from '../../src/features/integrations/IntegrationSections';
import { readHowHidden, saveHowHidden } from '../../src/features/integrations/howPref';
import { integrationErrorText } from '../../src/features/integrations/errors';
import { TourAnchor } from '../../src/features/tour/TourAnchor';
import { useServers } from '../../src/stores/servers';
import { onOAuthFinished } from '../../src/stores/oauthPending';
import { toast } from '../../src/ui/Toast';
import { haptic } from '../../src/ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';

const IOS = Platform.OS === 'ios';

type EditorDraft =
  | { mode: 'custom' }
  | { mode: 'preset'; preset: IntegrationPreset }
  | { mode: 'imported'; found: AgentMcpServer }
  | { mode: 'edit'; integration: IntegrationView };

type EditorState = EditorDraft & {
  serverKey: string;
  instance: number;
};

type SelectionState = {
  serverKey: string;
  /** Uma por abertura: o estado guardado da folha (teste, login) não passa de uma abertura para outra. */
  instance: number;
  id: string;
  /** Usado apenas durante a transição de criação antes da lista refletir o item novo. */
  pendingNew?: IntegrationView;
  autoStartOAuth: boolean;
};

const serverScopeKey = (srv: { id: string; baseUrl: string; token?: string | null } | null | undefined) =>
  srv ? `${srv.id}::${srv.baseUrl}::${srv.token ?? ''}` : null;

export default function IntegrationsScreen() {
  const server = useServers((s) => s.active());
  const serverKey = serverScopeKey(server);
  // Lista, folhas abertas, criação em curso e o resultado de cada uma ficam com o servidor: sair e voltar mostra
  // como está ou como terminou, e o "Conectar" segue até o login mesmo com a tela fechada. As leituras síncronas
  // (`keptGet`) fazem o papel das refs, que se perderiam com a tela.
  const k = useKeptPage('integrations', server ? serverScope(server) : '');
  const [integrations, setIntegrations] = useKept<IntegrationView[] | null>(k('integrations'), null);
  const [presets, setPresets] = useKept<IntegrationPreset[]>(k('presets'), []);
  const [loading, setLoading] = useKept(k('loading'), false);
  const [error, setError] = useKept(k('error'), '');
  const [catalogError, setCatalogError] = useKept(k('catalogError'), '');
  const [foundAgent, setFoundAgent] = useKept<AgentMcpAgent | null>(k('foundAgent'), null);
  const [howShown, setHowShown] = useState(() => !readHowHidden());
  // Instância da folha do projeto próprio aberta; `null` fechada.
  const [ownOpen, setOwnOpen] = useKept<number | null>(k('ownOpen'), null);
  const [connecting, setConnecting] = useKept<string | null>(k('connecting'), null);
  // Falha de conectar, usar ou copiar, à parte das leituras: com a tela fechada o aviso passageiro some, este fica.
  const [actionError, setActionError] = useKept(k('actionError'), '');
  const scrollRef = useRef<ScrollView>(null);
  const addY = useRef<number | null>(null);
  const header = useHeaderHeight();
  const { theme } = useUnistyles();
  const [selection, setSelection] = useKept<SelectionState | null>(k('selection'), null);
  const [editor, setEditor] = useKept<EditorState | null>(k('editor'), null);
  const [found, setFound] = useKept<AgentMcpScan | null>(k('found'), null);
  const [foundError, setFoundError] = useKept(k('foundError'), '');
  // Outras máquinas (C7): lista própria, a falha dela não derruba a página.
  const [remote, setRemote] = useKept<RemoteMachine[] | null>(k('remote'), null);
  const [remoteError, setRemoteError] = useKept(k('remoteError'), '');
  const [remoteBusy, setRemoteBusy] = useKept<string | null>(k('remoteBusy'), null);
  const [copyTarget, setCopyTarget] = useKept<{ serverKey: string; id: string } | null>(k('copyTarget'), null);

  const serverRef = useRef(server);
  serverRef.current = server;
  const serverKeyRef = useRef(serverKey);
  serverKeyRef.current = serverKey;
  const nextSeq = useCallback((field: string) => {
    const n = keptGet(k(field), 0) + 1;
    keptSet(k(field), n);
    return n;
  }, [k]);
  const nextSelection = (id: string, extra: Omit<SelectionState, 'serverKey' | 'instance' | 'id'>, key = serverKey) =>
    key ? { serverKey: key, instance: nextSeq('selectionSeq'), id, ...extra } : null;

  const openEditor = useCallback((draft: EditorDraft) => {
    const key = serverKeyRef.current;
    if (!key) return;
    setEditor({ ...draft, serverKey: key, instance: nextSeq('editorSeq') });
  }, [nextSeq, setEditor]);

  const closeEditor = useCallback((instance?: number) => {
    const active = keptGet<EditorState | null>(k('editor'), null)?.instance;
    if (instance !== undefined && active !== instance) return;
    if (active !== undefined) keptClear(k(`editor:${active}`));
    setEditor(null);
  }, [k, setEditor]);

  // Como o editor: a folha antiga que termina uma remoção não fecha a aberta depois dela.
  const closeSelection = (instance?: number) => {
    const active = keptGet<SelectionState | null>(k('selection'), null)?.instance;
    if (instance !== undefined && active !== instance) return;
    if (active !== undefined) keptClear(k(`detail:${active}`));
    setSelection(null);
  };

  // Lista própria: falhar ao ler os agentes não pode derrubar as Integrações já configuradas.
  const loadFound = useCallback((opts?: { silent?: boolean }) => {
    const silent = opts?.silent ?? false;
    const now = keptTurn(k('foundTurn'));
    const current = serverRef.current;
    const currentKey = serverKeyRef.current;
    if (!current || !currentKey) return;
    if (!silent) setFoundError('');
    void listAgentMcpServers(current)
      .then((next) => {
        if (!now()) return;
        setFoundError('');
        setFound((prev) => keepSameAgentMcpScan(prev, next));
      })
      .catch((e: unknown) => {
        if (!now()) return;
        if (silent && keptGet(k('found'), null) !== null) {
          registrarDiag({
            evento: 'integrations.refresh_failed',
            nivel: 'aviso',
            tela: 'integrations',
            codigo: typeof (e as { code?: unknown } | null)?.code === 'string'
              ? (e as { code: string }).code
              : e instanceof Error ? e.name : 'erro',
            detalhe: 'found_silent_refresh_failed',
          }, current.baseUrl);
          return;
        }
        setFoundError(integrationErrorText(e));
      });
  }, [k]);

  const loadRemote = useCallback((opts?: { silent?: boolean }) => {
    const now = keptTurn(k('remoteTurn'));
    const current = serverRef.current;
    const currentKey = serverKeyRef.current;
    if (!current || !currentKey) return;
    if (!opts?.silent) setRemoteError('');
    void listRemoteIntegrations(current)
      .then((next) => {
        if (!now()) return;
        setRemoteError('');
        setRemote(next);
      })
      .catch((e: unknown) => {
        if (!now()) return;
        // Releitura automática com a lista já na tela: a falha vai ao diário, não ao cartão.
        if (opts?.silent && keptGet(k('remote'), null) !== null) {
          registrarDiag({
            evento: 'integrations.refresh_failed',
            nivel: 'aviso',
            tela: 'integrations',
            codigo: typeof (e as { code?: unknown } | null)?.code === 'string'
              ? (e as { code: string }).code
              : e instanceof Error ? e.name : 'erro',
            detalhe: 'remote_silent_refresh_failed',
          }, current.baseUrl);
          return;
        }
        setRemoteError(integrationErrorText(e) || m.integrations_remote_load_error());
      });
  }, [k]);

  // `listOnly`: depois de criar, só a lista muda; o catálogo continua o mesmo.
  const load = useCallback((opts?: { silent?: boolean; listOnly?: boolean }) => {
    const silent = opts?.silent ?? false;
    const now = keptTurn(k('turn'));
    const current = serverRef.current;
    const currentKey = serverKeyRef.current;
    if (!current || !currentKey) return;
    if (!silent) {
      keptSet(k('manualLoading'), true);
      setLoading(true);
      setError('');
    }
    loadFound(opts);
    loadRemote(opts);
    // O catálogo só serve para adicionar: a falha dele não esconde as integrações já conectadas.
    const readCatalog = opts?.listOnly ? null
      : listCatalog(current).then((presets) => ({ presets, failure: null }), (failure: unknown) => ({ presets: null, failure }));
    void Promise.all([listIntegrations(current), readCatalog])
      .then(([list, catalog]) => {
        if (!now()) return;
        setError('');
        setIntegrations(list);
        if (catalog?.presets) {
          setCatalogError('');
          setPresets(catalog.presets);
        } else if (catalog) {
          const e = catalog.failure;
          if (silent && keptGet<IntegrationPreset[]>(k('presets'), []).length) {
            registrarDiag({
              evento: 'integrations.refresh_failed',
              nivel: 'aviso',
              tela: 'integrations',
              codigo: typeof (e as { code?: unknown } | null)?.code === 'string'
                ? (e as { code: string }).code
                : e instanceof Error ? e.name : 'erro',
              detalhe: 'catalog_silent_refresh_failed',
            }, current.baseUrl);
          } else setCatalogError(`${m.integrations_catalog_load_error()} ${integrationErrorText(e)}`.trim());
        }
        setSelection((cur) => {
          if (!cur || cur.serverKey !== currentKey) return cur;
          if (list.some((item) => item.id === cur.id)) {
            return cur.pendingNew ? { ...cur, pendingNew: undefined } : cur;
          }
          // Recarga válida confirmou que o item não existe mais neste servidor.
          return null;
        });
      })
      .catch((e: unknown) => {
        if (!now()) return;
        if (silent) {
          // Atualização automática em segundo plano não derruba nem polui a lista já carregada.
          registrarDiag({
            evento: 'integrations.refresh_failed',
            nivel: 'aviso',
            tela: 'integrations',
            codigo: typeof (e as { code?: unknown } | null)?.code === 'string'
              ? (e as { code: string }).code
              : e instanceof Error ? e.name : 'erro',
            detalhe: 'silent_refresh_failed',
          }, current.baseUrl);
          return;
        }
        setError(integrationErrorText(e) || m.integrations_load_error());
      })
      .finally(() => {
        // Se uma carga silenciosa assumiu uma carga manual em andamento, ela encerra o indicador ao concluir.
        if (now() && (!silent || keptGet(k('manualLoading'), false))) {
          keptSet(k('manualLoading'), false);
          setLoading(false);
        }
      });
  }, [loadFound, loadRemote, k]);
  const hasLoaded = () => keptGet(k('integrations'), null) !== null;

  // Abrir relê por baixo do que está na tela: lista, folhas abertas e resultados ficam.
  useEffect(() => {
    load();
  }, [load, serverKey]);

  // Ao voltar do navegador após concluir o OAuth, atualiza o estado das integrações.
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => {
      if (state === 'active') load({ silent: hasLoaded() });
    });
    return () => sub.remove();
  }, [load]);

  // O retorno pelo link termina depois do `active` acima: a troca do código só acaba com a tela já de volta.
  useEffect(() => onOAuthFinished((serverId) => {
    if (serverId === serverRef.current?.id) load({ silent: hasLoaded() });
  }), [load]);

  const addFound = useCallback((picked: AgentMcpServer) => openEditor({ mode: 'imported', found: picked }), [openEditor]);

  const groups = useMemo(() => groupIntegrations(integrations ?? [], presets), [integrations, presets]);
  const connectedCount = useMemo(() => (integrations ?? []).filter((i) => i.status === 'ready').length, [integrations]);
  const attention = useMemo(() => (integrations ?? []).filter(integrationNeedsAttention), [integrations]);
  const google = useMemo(() => googleCardPresets(presets), [presets]);
  const ownPresets = useMemo(() => googleOwnPresets(presets), [presets]);
  const ownVideoMinutes = ownPresets.find((p) => p.setup_guide)?.setup_guide?.video_minutes;
  const hasAddable = useMemo(() => presets.some((p) => !p.hidden), [presets]);
  const foundAgents = useMemo(() => agentMcpAgents(found?.servers ?? []), [found]);
  const activeAgent = foundAgent && foundAgents.includes(foundAgent) ? foundAgent : null;
  const foundShown = useMemo(() => {
    if (!found) return [];
    if (!activeAgent) return found.servers;
    return found.servers.filter((s) => s.sources.some((src) => src.agent === activeAgent));
  }, [found, activeAgent]);

  const existingIds = useMemo(() => (integrations ?? []).map((i) => i.id), [integrations]);

  const activeSelection = selection && serverKey && selection.serverKey === serverKey ? selection : null;
  const activeEditor = editor && serverKey && editor.serverKey === serverKey ? editor : null;

  const selected = useMemo(() => {
    if (!activeSelection) return null;
    return integrations?.find((i) => i.id === activeSelection.id) ?? activeSelection.pendingNew ?? null;
  }, [activeSelection, integrations]);

  const sameServerScope = (ownerKey: string) => serverKeyRef.current === ownerKey;

  const open = (item: IntegrationView, autoStartOAuth = false) => {
    setSelection(nextSelection(item.id, { autoStartOAuth }));
  };

  // Login de novo: OAuth pela folha (no aparelho ou repassado ao computador); token pelo formulário de edição.
  const loginAgain = (item: IntegrationView) => {
    if (supportsIntegrationOAuth(item)) open(item, true);
    else openEditor({ mode: 'edit', integration: item });
  };

  const addCreated = (created: IntegrationView[]) => {
    setIntegrations((cur) => {
      const ids = new Set(created.map((x) => x.id));
      return [...(cur ?? []).filter((x) => !ids.has(x.id)), ...created];
    });
  };

  // Um clique pelo app do Hangar: o cartão já conta o aviso do provedor, então cria e vai direto ao login.
  const connectHangarApp = async (preset: IntegrationPreset) => {
    const current = serverRef.current;
    const key = serverKeyRef.current;
    // O estado do render chega atrasado: dois toques seguidos passariam pela checagem dele.
    if (!current || !key || keptGet(k('connecting'), null) !== null) return;
    const input = hangarAppIntegrationInput(preset, suggestIntegrationId(preset.id, existingIds));
    if (!input) {
      toast.erro(m.integrations_unknown_kind());
      return;
    }
    setConnecting(preset.id);
    setActionError('');
    // Se a pessoa abrir outro detalhe enquanto a criação corre, a resposta não o troca pela integração nova.
    const selectedAt = () => keptGet<SelectionState | null>(k('selection'), null)?.id ?? null;
    const selectionAtStart = selectedAt();
    try {
      const created = await createIntegration(current, input);
      if (!sameServerScope(key)) return;
      toast.ok(m.integrations_created());
      addCreated([created]);
      if (selectedAt() === selectionAtStart) {
        setSelection(nextSelection(created.id, { pendingNew: created, autoStartOAuth: true }, key));
      }
      load({ silent: true, listOnly: true });
    } catch (e) {
      if (sameServerScope(key)) { toast.erro(integrationErrorText(e)); setActionError(integrationErrorText(e)); }
    } finally {
      if (sameServerScope(key)) setConnecting(null);
    }
  };

  const connectPreset = (preset: IntegrationPreset) => {
    haptic.selection();
    // O Slack segue pela folha, que mostra o aviso dele antes de conectar.
    if (preset.auth_kind === 'oauth_hangar_app' && preset.id !== 'slack-app') void connectHangarApp(preset);
    else openEditor({ mode: 'preset', preset });
  };

  // "Usar daqui" vale mesmo com a dona desligada: só muda o ajuste desta máquina.
  const useRemote = async (machine: RemoteMachine, item: RemoteIntegration, use: boolean) => {
    const current = serverRef.current;
    const key = serverKeyRef.current;
    if (!current || !key || keptGet(k('remoteBusy'), null) !== null) return;
    const hiddenKey = remoteKey(machine, item);
    setRemoteBusy(hiddenKey);
    setActionError('');
    try {
      const hidden = await setRemoteHidden(current, hiddenKey, !use);
      if (!sameServerScope(key)) return;
      setRemote((cur) => cur?.map((mc) => mc.server_id !== machine.server_id ? mc : {
        ...mc,
        integrations: mc.integrations.map((it) => ({ ...it, hidden_here: hidden.includes(remoteKey(mc, it)) })),
      }) ?? cur);
    } catch (e) {
      if (sameServerScope(key)) {
        const text = m.integrations_remote_toggle_failed({ reason: integrationErrorText(e) });
        toast.erro(text);
        setActionError(text);
      }
    } finally {
      if (sameServerScope(key)) setRemoteBusy(null);
    }
  };

  const copyHere = async (machine: RemoteMachine, item: RemoteIntegration) => {
    const current = serverRef.current;
    const key = serverKeyRef.current;
    if (!current || !key || keptGet(k('remoteBusy'), null) !== null) return;
    setRemoteBusy(`copy:${remoteKey(machine, item)}`);
    setActionError('');
    try {
      const results = await copyIntegrationHere(current, machine.server_id, item.id);
      if (!sameServerScope(key)) return;
      const text = results.map((r) => copyResultText(r, m.integrations_this_machine(), item.id)).join(' · ');
      if (results.length > 0 && results.every(copyResultOk)) toast.ok(text);
      else {
        toast.erro(text || m.integrations_load_error());
        setActionError(text || m.integrations_load_error());
      }
      load({ silent: true, listOnly: true });
    } catch (e) {
      if (sameServerScope(key)) { toast.erro(integrationErrorText(e)); setActionError(integrationErrorText(e)); }
    } finally {
      if (sameServerScope(key)) setRemoteBusy(null);
    }
  };

  const copyIntegrationView = copyTarget && serverKey && copyTarget.serverKey === serverKey
    ? integrations?.find((i) => i.id === copyTarget.id) ?? null
    : null;

  const scrollToY = (y: number | null) => {
    if (y === null) return;
    scrollRef.current?.scrollTo({ y: Math.max(0, y - (IOS ? header : 0) - theme.base.space[2]), animated: true });
  };
  const goAdd = () => scrollToY(addY.current);
  const toggleHow = () => {
    setHowShown(!howShown);
    saveHowHidden(howShown);
  };
  const trackY = (ref: { current: number | null }) => (e: LayoutChangeEvent) => { ref.current = e.nativeEvent.layout.y; };

  return (
    <Pagina
      scrollRef={scrollRef}
      refreshControl={
        server ? <RefreshControl refreshing={loading && integrations !== null} onRefresh={() => load()} /> : undefined
      }
    >
      <Stack.Screen options={{ title: m.integrations_title() }} />

      {!server ? (
        <InfoNotice text={m.integrations_load_error()} />
      ) : !integrations && loading ? (
        <InfoNotice text={m.integrations_loading()} />
      ) : !integrations && error ? (
        <>
          <Notice text={error} error />
          <MachineGroup>
            <MachineRow title={m.integrations_retry()} action onPress={() => load()} />
          </MachineGroup>
        </>
      ) : integrations ? (
        <>
          {error ? <Notice text={error} error /> : null}
          {actionError ? <Notice text={actionError} error /> : null}
          <IntegrationsHero connected={connectedCount} attention={attention.length} onHow={toggleHow} onAdd={goAdd} />
          {howShown ? <HowItWorks onHide={toggleHow} /> : null}
          {attention.map((item) => (
            <AttentionBanner
              key={item.id}
              item={item}
              onView={() => open(item)}
              onLogin={supportsIntegrationOAuth(item) || item.auth.kind === 'bearer' ? () => loginAgain(item) : undefined}
            />
          ))}

          <SectionHead title={m.integrations_mine_heading()} hint={integrations.length ? m.integrations_mine_hint_touch() : undefined} />
          {integrations.length === 0 ? <InfoNotice text={m.integrations_empty()} /> : null}
          <MineList groups={groups} onOpen={(item) => open(item)} onAdd={goAdd} />

          <RemoteSection
            machines={remote}
            error={remoteError}
            busyKey={remoteBusy}
            onRetry={() => loadRemote()}
            onUse={(machine, item, use) => void useRemote(machine, item, use)}
            onCopyHere={(machine, item) => void copyHere(machine, item)}
          />

          <SectionHead title={m.integrations_add_heading()} hint={m.integrations_add_hint()} onLayout={trackY(addY)} />
          {catalogError ? (
            <>
              <Notice text={catalogError} error />
              <MachineGroup>
                <MachineRow title={m.integrations_retry()} action disabled={loading} onPress={() => load()} />
              </MachineGroup>
            </>
          ) : !hasAddable ? <InfoNotice text={m.integrations_catalog_empty()} /> : null}
          {google ? (
            <TourAnchor id="settings-integrations-google">
              <GoogleCard
                mode={google.mode}
                presets={google.presets}
                integrations={integrations}
                busyId={connecting}
                ownAvailable={ownPresets.length > 0}
                ownVideoMinutes={ownVideoMinutes}
                onConnect={connectPreset}
                onOpen={(item) => open(item)}
                onOwn={() => setOwnOpen(nextSeq('ownSeq'))}
              />
            </TourAnchor>
          ) : null}
          <CatalogSection
            presets={presets}
            integrations={integrations}
            busyId={connecting}
            onConnect={connectPreset}
            onOpen={(item) => open(item)}
          />
          <CustomFooter onCustom={() => openEditor({ mode: 'custom' })} onRefresh={() => load()} refreshing={loading} />

          <FoundSection
            found={found}
            foundError={foundError}
            shown={foundShown}
            agents={foundAgents}
            agent={activeAgent}
            onAgent={setFoundAgent}
            onAdd={addFound}
            onRetry={() => loadFound()}
          />
        </>
      ) : null}

      {server && serverKey && ownOpen !== null ? (
        <OwnProjectSheet
          key={ownOpen}
          server={server}
          presets={ownPresets}
          existingIntegrations={integrations ?? []}
          onClose={() => setOwnOpen(null)}
          onCreated={(created, complete) => {
            if (!sameServerScope(serverKey)) return;
            addCreated(created);
            // Folha fechada (ou reaberta) durante o lote: a lista recebe o que entrou, mas nada fecha nem abre login.
            if (complete && keptGet(k('ownOpen'), null) === ownOpen) {
              setOwnOpen(null);
              setSelection(nextSelection(created[0].id, { pendingNew: created[0], autoStartOAuth: true }, serverKey));
            }
            load({ silent: true, listOnly: true });
          }}
        />
      ) : null}

      {server && serverKey && activeSelection && selected ? (
        <IntegrationDetailSheet
          // Uma instância por alvo: trocar de integração não herda o `busy` do login da anterior.
          key={`${activeSelection.serverKey}:${activeSelection.instance}`}
          keep={k(`detail:${activeSelection.instance}`)}
          server={server}
          integration={selected}
          presetGroup={selected.preset ? presetGroup(presets.find((p) => p.id === selected.preset) ?? { id: selected.preset }) : null}
          autoStartOAuth={activeSelection.autoStartOAuth}
          onClose={() => {
            if (!sameServerScope(activeSelection.serverKey)) return;
            closeSelection(activeSelection.instance);
          }}
          onChanged={(updated) => {
            if (!sameServerScope(activeSelection.serverKey)) return;
            if (updated) {
              setIntegrations((cur) => (cur ? cur.map((item) => (item.id === updated.id ? updated : item)) : cur));
            }
            load();
          }}
          onEdit={(item) => {
            if (!sameServerScope(activeSelection.serverKey)) return;
            closeSelection(activeSelection.instance);
            openEditor({ mode: 'edit', integration: item });
          }}
          machines={remote}
          machinesError={remoteError}
          onRetryMachines={() => loadRemote()}
          onCopyTo={(item) => {
            if (!sameServerScope(activeSelection.serverKey)) return;
            closeSelection(activeSelection.instance);
            setCopyTarget({ serverKey: activeSelection.serverKey, id: item.id });
          }}
        />
      ) : null}

      {server && copyIntegrationView ? (
        <CopyToSheet
          key={`${serverKey}:${copyIntegrationView.id}`}
          server={server}
          integration={copyIntegrationView}
          machines={remote ?? []}
          onClose={() => setCopyTarget(null)}
          onCopied={() => load({ silent: true, listOnly: true })}
        />
      ) : null}

      {server && activeEditor ? (
        <IntegrationEditorSheet
          key={activeEditor.instance}
          keep={k(`editor:${activeEditor.instance}`)}
          server={server}
          preset={
            activeEditor.mode === 'preset'
              ? activeEditor.preset
              : activeEditor.mode === 'edit'
                ? (presets.find((p) => p.id === activeEditor.integration.preset) ?? null)
                : null
          }
          editing={activeEditor.mode === 'edit' ? activeEditor.integration : null}
          imported={activeEditor.mode === 'imported' ? activeEditor.found : null}
          existingIds={existingIds}
          existingIntegrations={integrations ?? []}
          onClose={() => {
            if (!sameServerScope(activeEditor.serverKey)) return;
            closeEditor(activeEditor.instance);
          }}
          onSaved={(saved, { isNew }) => {
            // Descarta gravação que concluiu depois da troca de escopo (máquina, URL ou token).
            if (!sameServerScope(activeEditor.serverKey)) return;
            setIntegrations((cur) => {
              if (!cur) return [saved];
              const idx = cur.findIndex((x) => x.id === saved.id);
              if (idx >= 0) return cur.map((x) => (x.id === saved.id ? saved : x));
              return [...cur, saved];
            });
            // Só abre detalhe/OAuth se esta gravação ainda pertencer à instância ativa do editor.
            if (keptGet<EditorState | null>(k('editor'), null)?.instance === activeEditor.instance) {
              // A integração nova abre na hora: a pessoa vê onde ela entrou e o que fazer em seguida (Testar, ou o login).
              if (isNew) {
                setSelection(nextSelection(saved.id, { pendingNew: saved, autoStartOAuth: supportsIntegrationOAuth(saved) },
                  activeEditor.serverKey));
              }
            }
            load();
          }}
        />
      ) : null}
    </Pagina>
  );
}
