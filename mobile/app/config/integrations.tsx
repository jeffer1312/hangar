import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AppState, Platform, RefreshControl, type LayoutChangeEvent, type ScrollView } from 'react-native';
import { Stack } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { useUnistyles } from 'react-native-unistyles';
import {
  agentMcpAgents,
  catalogCategories,
  catalogGridPresets,
  createIntegration,
  googleCardPresets,
  googleOwnPresets,
  groupIntegrations,
  hangarAppIntegrationInput,
  integrationNeedsAttention,
  integrationsSummary,
  isGoogleHangarApp,
  keepSameAgentMcpScan,
  listAgentMcpServers,
  listCatalog,
  listIntegrations,
  registrarDiag,
  suggestIntegrationId,
  supportsIntegrationOAuth,
  type AgentMcpAgent,
  type AgentMcpScan,
  type AgentMcpServer,
  type IntegrationPreset,
  type IntegrationView,
} from '@hangar/core';
import { Pagina } from '../../src/features/config/Pagina';
import { InfoNotice } from '../../src/features/config/InfoNotice';
import { MachineGroup, MachineRow } from '../../src/features/machines/MachineRows';
import { Notice } from '../../src/features/machines/parts';
import { IntegrationDetailSheet } from '../../src/features/integrations/IntegrationSheets';
import { IntegrationEditorSheet } from '../../src/features/integrations/IntegrationEditorSheet';
import { OwnProjectSheet } from '../../src/features/integrations/OwnProjectSheet';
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
  const [integrations, setIntegrations] = useState<IntegrationView[] | null>(null);
  const [presets, setPresets] = useState<IntegrationPreset[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [category, setCategory] = useState<string | null>(null);
  const [foundAgent, setFoundAgent] = useState<AgentMcpAgent | null>(null);
  const [howShown, setHowShown] = useState(() => !readHowHidden());
  const [ownOpen, setOwnOpen] = useState(false);
  const [connecting, setConnecting] = useState<string | null>(null);
  const scrollRef = useRef<ScrollView>(null);
  const addY = useRef<number | null>(null);
  const header = useHeaderHeight();
  const { theme } = useUnistyles();
  const [selection, setSelection] = useState<SelectionState | null>(null);
  const [editor, setEditor] = useState<EditorState | null>(null);
  const [found, setFound] = useState<AgentMcpScan | null>(null);
  const [foundError, setFoundError] = useState('');

  const generation = useRef(0);
  const hasLoadedRef = useRef(false);
  const manualLoadingRef = useRef(false);
  const editorSeqRef = useRef(0);
  const foundGeneration = useRef(0);
  const foundLoadedRef = useRef(false);
  const activeEditorInstanceRef = useRef<number | null>(null);
  const serverRef = useRef(server);
  serverRef.current = server;
  const serverKeyRef = useRef(serverKey);
  serverKeyRef.current = serverKey;

  const openEditor = useCallback((draft: EditorDraft) => {
    const key = serverKeyRef.current;
    if (!key) return;
    const instance = ++editorSeqRef.current;
    activeEditorInstanceRef.current = instance;
    setEditor({ ...draft, serverKey: key, instance });
  }, []);

  const closeEditor = useCallback((instance?: number) => {
    if (instance !== undefined && activeEditorInstanceRef.current !== instance) return;
    activeEditorInstanceRef.current = null;
    setEditor(null);
  }, []);

  // Lista própria: falhar ao ler os agentes não pode derrubar as Integrações já configuradas.
  const loadFound = useCallback((opts?: { silent?: boolean }) => {
    const silent = opts?.silent ?? false;
    const now = ++foundGeneration.current;
    const current = serverRef.current;
    const currentKey = serverKeyRef.current;
    if (!current || !currentKey) return;
    if (!silent) setFoundError('');
    void listAgentMcpServers(current)
      .then((next) => {
        if (now !== foundGeneration.current || serverKeyRef.current !== currentKey) return;
        foundLoadedRef.current = true;
        setFoundError('');
        setFound((prev) => keepSameAgentMcpScan(prev, next));
      })
      .catch((e: unknown) => {
        if (now !== foundGeneration.current || serverKeyRef.current !== currentKey) return;
        if (silent && foundLoadedRef.current) {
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
  }, []);

  const load = useCallback((opts?: { silent?: boolean }) => {
    const silent = opts?.silent ?? false;
    const now = ++generation.current;
    const current = serverRef.current;
    const currentKey = serverKeyRef.current;
    if (!current || !currentKey) return;
    if (!silent) {
      manualLoadingRef.current = true;
      setLoading(true);
      setError('');
    }
    loadFound(opts);
    void Promise.all([listIntegrations(current), listCatalog(current)])
      .then(([list, catalog]) => {
        if (now !== generation.current || serverKeyRef.current !== currentKey) return;
        hasLoadedRef.current = true;
        setError('');
        setIntegrations(list);
        setPresets(catalog);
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
        if (now !== generation.current || serverKeyRef.current !== currentKey) return;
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
        if (now === generation.current && serverKeyRef.current === currentKey && (!silent || manualLoadingRef.current)) {
          manualLoadingRef.current = false;
          setLoading(false);
        }
      });
  }, [loadFound]);

  useEffect(() => {
    hasLoadedRef.current = false;
    manualLoadingRef.current = false;
    activeEditorInstanceRef.current = null;
    setLoading(false);
    setIntegrations(null);
    setPresets([]);
    setError('');
    setSelection(null);
    setEditor(null);
    setOwnOpen(false);
    setConnecting(null);
    foundLoadedRef.current = false;
    setFound(null);
    setFoundError('');
    load();
    return () => {
      generation.current++;
      foundGeneration.current++;
      manualLoadingRef.current = false;
      activeEditorInstanceRef.current = null;
    };
  }, [load, serverKey]);

  // Ao voltar do navegador após concluir o OAuth, atualiza o estado das integrações.
  useEffect(() => {
    const sub = AppState.addEventListener('change', (state) => {
      if (state === 'active') load({ silent: hasLoadedRef.current });
    });
    return () => sub.remove();
  }, [load]);

  // O retorno pelo link termina depois do `active` acima: a troca do código só acaba com a tela já de volta.
  useEffect(() => onOAuthFinished((serverId) => {
    if (serverId === serverRef.current?.id) load({ silent: hasLoadedRef.current });
  }), [load]);

  const addFound = useCallback((picked: AgentMcpServer) => openEditor({ mode: 'imported', found: picked }), [openEditor]);

  const groups = useMemo(() => groupIntegrations(integrations ?? [], presets), [integrations, presets]);
  const summary = useMemo(() => integrationsSummary(integrations ?? []), [integrations]);
  const attention = useMemo(() => (integrations ?? []).filter(integrationNeedsAttention), [integrations]);
  const google = useMemo(() => googleCardPresets(presets), [presets]);
  const ownPresets = useMemo(() => googleOwnPresets(presets), [presets]);
  // Filtro que deixou de existir (catálogo ou leitura nova) volta para "Todos" em vez de esconder tudo.
  const activeCategory = category && catalogCategories(presets).includes(category) ? category : null;
  const gridShown = useMemo(() => catalogGridPresets(presets, { query, category: activeCategory }), [presets, query, activeCategory]);
  const hasAddable = useMemo(() => presets.some((p) => !p.hidden), [presets]);
  const hasGrid = useMemo(() => catalogGridPresets(presets).length > 0, [presets]);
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
    if (!serverKey) return;
    setSelection({ serverKey, id: item.id, autoStartOAuth });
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

  // Google de um clique: os três passos do cartão já contam o aviso do Google, então cria e vai direto ao login.
  const connectGoogleApp = async (preset: IntegrationPreset) => {
    const current = serverRef.current;
    const key = serverKeyRef.current;
    if (!current || !key || connecting) return;
    const input = hangarAppIntegrationInput(preset, suggestIntegrationId(preset.id, existingIds));
    if (!input) {
      toast.erro(m.integrations_unknown_kind());
      return;
    }
    setConnecting(preset.id);
    try {
      const created = await createIntegration(current, input);
      if (!sameServerScope(key)) return;
      toast.ok(m.integrations_created());
      addCreated([created]);
      setSelection({ serverKey: key, id: created.id, pendingNew: created, autoStartOAuth: true });
      load();
    } catch (e) {
      if (sameServerScope(key)) toast.erro(integrationErrorText(e));
    } finally {
      if (sameServerScope(key)) setConnecting(null);
    }
  };

  const connectPreset = (preset: IntegrationPreset) => {
    haptic.selection();
    if (isGoogleHangarApp(preset.id, preset.auth_kind)) void connectGoogleApp(preset);
    else openEditor({ mode: 'preset', preset });
  };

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
          <IntegrationsHero connected={summary.connected} attention={summary.attention} onHow={toggleHow} onAdd={goAdd} />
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

          <SectionHead title={m.integrations_add_heading()} hint={m.integrations_add_hint()} onLayout={trackY(addY)} />
          {!hasAddable ? <InfoNotice text={m.integrations_catalog_empty()} /> : null}
          {google ? (
            <TourAnchor id="settings-integrations-google">
              <GoogleCard
                mode={google.mode}
                presets={google.presets}
                integrations={integrations}
                busyId={connecting}
                ownAvailable={ownPresets.length > 0}
                onConnect={connectPreset}
                onOpen={(item) => open(item)}
                onOwn={() => setOwnOpen(true)}
              />
            </TourAnchor>
          ) : null}
          {hasGrid ? (
            <CatalogSection
              all={presets}
              shown={gridShown}
              integrations={integrations}
              query={query}
              onQuery={setQuery}
              category={activeCategory}
              onCategory={setCategory}
              busyId={connecting}
              onConnect={connectPreset}
              onOpen={(item) => open(item)}
            />
          ) : null}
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

      {server && serverKey && ownOpen ? (
        <OwnProjectSheet
          server={server}
          presets={ownPresets}
          existingIntegrations={integrations ?? []}
          onClose={() => setOwnOpen(false)}
          onCreated={(created, complete) => {
            if (!sameServerScope(serverKey)) return;
            addCreated(created);
            if (complete) {
              setOwnOpen(false);
              setSelection({ serverKey, id: created[0].id, pendingNew: created[0], autoStartOAuth: true });
            }
            load();
          }}
        />
      ) : null}

      {server && serverKey && activeSelection && selected ? (
        <IntegrationDetailSheet
          server={server}
          integration={selected}
          autoStartOAuth={activeSelection.autoStartOAuth}
          onClose={() => {
            if (!sameServerScope(activeSelection.serverKey)) return;
            setSelection(null);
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
            setSelection(null);
            openEditor({ mode: 'edit', integration: item });
          }}
        />
      ) : null}

      {server && activeEditor ? (
        <IntegrationEditorSheet
          key={activeEditor.instance}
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
            if (activeEditorInstanceRef.current === activeEditor.instance) {
              // A integração nova abre na hora: a pessoa vê onde ela entrou e o que fazer em seguida (Testar, ou o login).
              if (isNew) {
                setSelection({
                  serverKey: activeEditor.serverKey,
                  id: saved.id,
                  pendingNew: saved,
                  autoStartOAuth: supportsIntegrationOAuth(saved),
                });
              }
            }
            load();
          }}
        />
      ) : null}
    </Pagina>
  );
}
