import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { openCodeModelRow, parseStatusLine, rotuloModelo, getModelOptions, getPiModels, getKimiModels, getCodexModels, getAntigravityModels, getOpenCodeModels, setModelEffort, setEngineModel, setPiModel, setKimiModel, setCodexModel, setAntigravityModel, setOpenCodeModel } from '@hangar/core';
import type { CodexModelsResponse } from '@hangar/core';
import { chatStore } from '../../stores/chat';
import { useSessions } from '../../stores/sessions';
import { useServers } from '../../stores/servers';
import { recordOpenCodeModel } from '../../stores/openCodePicker';
import * as m from '@hangar/core/src/paraglide/messages';
import type { PillMenuItem } from './PillMenu';
import { modelItemKey, pillLabels, type Chosen } from './pills';
import { spacedModel } from '../../chat/usage';

interface Args {
  serverId: string;
  name: string;
  provider: string | null;
  chosen: Chosen;
  onChosen: (next: Chosen) => void;
  // Expõe confirmações na conversa e falhas que impedem a troca.
  close: () => void;
}

// A statusline escreve "Opus5.5·1M" e a lista do Claude, "Opus 5.5": compara sem espaço, pontuação
// e o sufixo de contexto, senão o modelo atual nunca aparece marcado.
const semEnfeite = (s: string) => s.split('·')[0].toLowerCase().replace(/[^a-z0-9]/g, '');
const fullModelName = (s: string) => s.toLowerCase().replace(/\(1m context\)|·1m|\[1m\]/g, '1m').replace(/[^a-z0-9]/g, '');
function mesmoModelo(nome: string, statusModel: string | null | undefined): boolean {
  return !!statusModel && semEnfeite(nome) === semEnfeite(statusModel);
}

type Catalog =
  | { kind: 'codex'; data: CodexModelsResponse }
  | { kind: 'claude' | 'engine'; names: Map<string, string> }
  | { kind: 'other' };

export function useModelControl({ serverId, name, provider, chosen, onChosen, close }: Args) {
  const chat = chatStore(serverId, name);
  const server = useServers((s) => s.servers.find((x) => x.id === serverId) ?? null);
  const statusLine = chat.use((s) => s.statusLine);
  // No provedor vinculado, a lista confirma o modelo antes da primeira linha de status do processo novo.
  const session = useSessions((s) => s.byServerRecord?.[serverId]?.find((x) => x.name === name)
    ?? s.rows.find((x) => x.serverId === serverId && x.name === name) ?? null);
  const statusFields = useMemo(() => {
    const fields = parseStatusLine(statusLine, session);
    const boundModel = provider === 'claude' && session?.engine_binding ? session.model?.trim() : null;
    return fields && boundModel ? { ...fields, model: boundModel } : fields;
  }, [statusLine, session, provider]);

  const isCodex = provider === 'codex';
  // omp é o fork do Pi: mesmo seletor, mesmos endpoints.
  const isPi = provider === 'pi' || provider === 'omp';
  const isKimi = provider === 'kimi';
  // O esforço do Antigravity vem no id do modelo (`gemini-4-neon-high`), escolhido pela mesma lista.
  const isAntigravity = provider === 'antigravity';
  const isOpenCode = provider === 'opencode';

  const [tempError, setTempError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [items, setItems] = useState<PillMenuItem[]>([]);
  const catalog = useRef<Catalog>({ kind: 'other' });

  // Um timer só: o de uma falha anterior apagaria a mensagem da nova antes dos 8 s.
  const flashTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(flashTimer.current), []);
  const flash = useCallback((msg: string) => {
    setTempError(msg);
    clearTimeout(flashTimer.current);
    flashTimer.current = setTimeout(() => setTempError(null), 8000);
  }, []);

  const model = pillLabels(statusFields, chosen).model;
  const selectedItems = useMemo(() => {
    if (!model) return items;
    const name = fullModelName(model);
    const named = items.filter(item => fullModelName(item.label) === name);
    const exact = items.find(item => item.id === model || item.hint === model) ?? (named.length === 1 ? named[0] : null);
    if (!exact) return items;
    return items.map(item => ({ ...item, selected: item === exact }));
  }, [items, model]);
  // Pelo modelo em uso, não pela linha marcada: com nomes repetidos na lista, a marca fica na anterior.
  // Sem diferença de maiúsculas: antes da primeira resposta o modelo é o apelido da abertura já como rótulo ("Haiku").
  const efforts = useMemo(() => model ? (items.find((it) => it.id?.toLowerCase() === model.toLowerCase()) ?? items.find((it) => fullModelName(it.label) === fullModelName(model))
    ?? items.find((it) => mesmoModelo(it.label, rotuloModelo(model))))?.efforts : undefined, [items, model]);
  // No OpenCode o modelo é `provedor/modelo`: a pílula fica com o modelo, e a lista mostra os dois.
  const display = tempError ?? (model ? (isAntigravity ? rotuloModelo(model) : isOpenCode ? model.slice(model.indexOf('/') + 1) : spacedModel(model)) : m.composer_modelo());

  const load = useCallback(async (refresh = false) => {
    if (!server) { setItems([]); setError(m.chat_servidor_removido()); return; }
    setLoading(true);
    setError(null);
    setNotice(null);
    const current = chosen.model ?? statusFields?.model;
    try {
      if (isAntigravity) {
        const res = await getAntigravityModels(name, server);
        const active = chosen.model ?? res.current ?? current;
        setItems(res.models.map((mo) => ({
          id: mo.id, label: mo.name || mo.id, hint: mo.id, selected: mo.id === active || mo.name === active,
        })));
      } else if (isOpenCode) {
        const res = await getOpenCodeModels(name, server);
        const active = chosen.model ?? res.current;
        setItems(res.models.map((mo) => openCodeModelRow(mo, mo.id === active)));
      } else if (isCodex) {
        const res = await getCodexModels(name, server);
        catalog.current = { kind: 'codex', data: res };
        setItems(res.models.map((mo) => ({
          id: mo.model, label: mo.displayName ?? mo.model, hint: mo.description ?? undefined,
          selected: mo.model === (chosen.model ?? res.current.model),
        })));
      } else if (isPi) {
        const res = await getPiModels(name, server);
        setItems(res.models.map((mo) => ({
          label: mo.name ?? mo.id, hint: `${mo.provider}/${mo.id}`, selected: (mo.name ?? mo.id) === current,
        })));
      } else if (isKimi) {
        const res = await getKimiModels(name, server);
        setItems(res.models.map((mo) => ({ id: mo.alias, label: mo.name, hint: mo.alias, selected: mo.name === current })));
      } else {
        const res = refresh ? await getModelOptions(name, server, { refresh: true }) : await getModelOptions(name, server);
        const isSelected = (mo: (typeof res.models)[number]) =>
          chosen.model ? (mo.name ?? mo.id) === chosen.model || mo.id === chosen.model : mesmoModelo(mo.name ?? mo.id, current);
        const models = res.models;
        catalog.current = { kind: res.kind, names: new Map(models.map((mo) => [mo.id, mo.name ?? mo.id])) };
        setItems(models.map((mo) => ({
          id: mo.id, label: mo.name ?? mo.id, hint: mo.desc ?? undefined, selected: isSelected(mo), efforts: mo.efforts,
        })));
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setLoading(false);
    }
  }, [name, server, isCodex, isPi, isKimi, isAntigravity, isOpenCode, chosen.model, statusFields?.model]);

  const select = useCallback(
    async (it: PillMenuItem) => {
      if (!server) { setNotice(m.chat_servidor_removido()); return; }
      const id = it.id ?? it.label;
      const applyChoice = (next: Chosen) => {
        const key = modelItemKey(it);
        setItems(current => current.map(item => ({ ...item, selected: modelItemKey(item) === key })));
        onChosen(next);
      };
      setNotice(null);
      try {
        const cat = catalog.current;
        if (isCodex && cat.kind === 'codex') {
          // Trocar de modelo leva o nível padrão do NOVO: o antigo pode nem existir na lista dele.
          const md = cat.data.models.find((x) => x.model === id);
          const currentModel = chosen.model ?? statusFields?.model ?? cat.data.current.model;
          const effort = id === currentModel
            ? (chosen.effort ?? statusFields?.effort ?? cat.data.current.effort ?? md?.defaultEffort ?? null)
            : (md?.defaultEffort ?? md?.efforts[0]?.value ?? null);
          await setCodexModel(name, id, effort, server);
          applyChoice({ model: id, effort });
        } else if (isPi) {
          const alias = it.hint ?? it.label;
          const slash = alias.indexOf('/');
          const res = await setPiModel(name, { provider: slash >= 0 ? alias.slice(0, slash) : undefined, model: slash >= 0 ? alias.slice(slash + 1) : alias }, server);
          applyChoice({ ...chosen, model: res.current?.name ?? res.current?.id ?? it.label, effort: res.thinking ?? chosen.effort });
        } else if (isKimi) {
          const res = await setKimiModel(name, { model: id }, server);
          applyChoice({ ...chosen, model: res.current?.name ?? it.label });
        } else if (isAntigravity) {
          // O id que ficou, como o da lista: a sessão solta a escolha quando a lista o confirma.
          const res = await setAntigravityModel(name, id, server);
          applyChoice({ ...chosen, model: res.current || id });
        } else if (isOpenCode) {
          // Trocar só o modelo volta o esforço ao padrão dele: o escolhido antes não vale mais.
          const res = await setOpenCodeModel(name, { model: id }, server);
          recordOpenCodeModel(provider, res.current || id);
          applyChoice({ model: res.current || id, effort: res.effort });
        } else if (cat.kind === 'engine') {
          // Sessão de motor: o id do provedor é o rótulo, e a troca vale só nesta sessão.
          const res = await setEngineModel(name, { model: id, effort: chosen.effort ?? statusFields?.effort ?? undefined }, server);
          applyChoice({ ...chosen, model: res.model });
          if (res.effort_error) {
            setNotice(m.modelo_trocado_esforco_nao({ erro: res.effort_error }));
            return;
          }
        } else {
          const res = await setModelEffort(name, { model: id, scope: 'session' }, server);
          // A confirmação precisa ficar acessível na conversa antes de continuar os ajustes.
          if (res?.pending_confirm) { close(); return; }
          const label = cat.kind === 'claude' ? cat.names.get(id) : undefined;
          applyChoice({
            ...chosen,
            model: id === 'default' ? null : label?.replace(/\s*\(1M context\)/i, '·1M').trim() || id.charAt(0).toUpperCase() + id.slice(1),
          });
        }
      } catch (e) {
        const status = (e as { status?: number }).status;
        const msg = e instanceof Error ? e.message : String(e);
        if (status === 409) {
          close();
          flash(msg || m.composer_sessao_trabalhando());
        } else {
          setNotice(msg);
        }
      }
    },
    [name, server, provider, isCodex, isPi, isKimi, isAntigravity, isOpenCode, chosen, onChosen, statusFields?.model, statusFields?.effort, flash, close],
  );

  const refresh = useCallback(() => load(true), [load]);
  return { model, efforts, display, failed: tempError !== null, items: selectedItems, loading, error, notice, load, select,
    refresh: !isCodex && !isPi && !isKimi && !isAntigravity && !isOpenCode ? refresh : undefined };
}