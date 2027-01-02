import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { MOBILE_TIPS } from '@hangar/core';
import {
  GROUP_SEAL_PAGE,
  availablePages,
  groupIds,
  groupOfPage,
  groupPages,
  groupSubtitle,
  headings,
  isGroupId,
  pageScopeSubtitle,
  searchSettings,
} from './settingsCatalog';

describe('settingsCatalog', () => {
  it('resolve todos os 7 grupos com selo e subtítulo das páginas disponíveis', () => {
    const available = availablePages(true, true);
    expect(groupIds).toHaveLength(7);
    for (const id of groupIds) {
      expect(isGroupId(id)).toBe(true);
      expect(GROUP_SEAL_PAGE[id]).toBeTruthy();
      const pages = groupPages(id, available);
      expect(pages.length).toBeGreaterThan(0);
      expect(groupSubtitle(pages)).toContain(pages[0].title());
    }
    expect(isGroupId('inexistente')).toBe(false);
    expect(isGroupId('toString')).toBe(false);
    expect(isGroupId('constructor')).toBe(false);
    expect(isGroupId(['projects'])).toBe(false);
    expect(isGroupId(undefined)).toBe(false);
  });

  it('reflete o escopo real de sessões, assistente, Connect e servidores', () => {
    const available = availablePages(true, true);
    expect(pageScopeSubtitle(available.get('sessions')!.scope, 'srv')).toBe(m.native_settings_scope_own_machines());
    expect(pageScopeSubtitle(available.get('assistant')!.scope, 'srv')).toBe(m.native_settings_scope_assistant_server());
    expect(pageScopeSubtitle(available.get('connect')!.scope, 'srv')).toBe(m.native_settings_scope_connect_account());
    expect(pageScopeSubtitle(available.get('servers')!.scope, 'srv')).toBe(m.native_settings_scope_saved_machines());
    expect(pageScopeSubtitle(available.get('general')!.scope, 'srv')).toBe(m.native_settings_scope_device());
    expect(pageScopeSubtitle(available.get('accounts')!.scope, 'srv')).toBe(m.config_modal_em({ nome: 'srv' }));
  });

  it('oculta Atualizações e Manual quando docsVisible é falso', () => {
    const withoutDocs = availablePages(false, true);
    expect(withoutDocs.has('updates')).toBe(false);
    expect(withoutDocs.has('manual')).toBe(false);
    expect(withoutDocs.has('about')).toBe(true);
  });

  it('mostra a Bancada, a busca e a dica dela só no servidor que já usa a bancada', () => {
    const without = availablePages(true, false);
    const withBench = availablePages(true, true);
    expect(without.has('bench')).toBe(false);
    expect(withBench.has('bench')).toBe(true);
    expect(without.size).toBe(withBench.size - 1);
    const agents = groupPages('agents', without);
    expect(agents.map((p) => p.page)).not.toContain('bench');
    expect(groupPages('agents', withBench)).toHaveLength(agents.length + 1);
    expect(groupSubtitle(agents)).not.toContain(m.native_settings_page_bench());
    const query = m.native_settings_page_bench();
    expect(searchSettings(query, without).some((h) => h.destination.page === 'bench')).toBe(false);
    expect(searchSettings(query, withBench).some((h) => h.destination.page === 'bench')).toBe(true);
    // A dica aparece quando a peça surge: sem a linha, nenhuma página desenha a peça dela.
    const tip = MOBILE_TIPS.find((t) => t.id === 'bench')!;
    expect([...without.values()].some((p) => p.anchor === tip.anchor)).toBe(false);
    expect(withBench.get('bench')?.anchor).toBe(tip.anchor);
  });

  it('Pastas de projetos abre o grupo Sessões e projetos e diz o que é', () => {
    const first = groupPages('projects', availablePages(true, true))[0];
    expect(first.route).toBe('/config/project-folders');
    expect(first.hint?.()).toBe(m.mobile_project_folders_hint());
  });

  it('a busca acha Hangar em outros apps pelo nome de cada app, e a dica aponta a linha dela', () => {
    const available = availablePages(true, true);
    for (const app of ['Muse', 'chatgpt', 'grok']) expect(searchSettings(app, available).some((h) => h.destination.page === 'outside_apps')).toBe(true);
    // Passa pela máquina principal, não pela ativa.
    expect(available.get('outside_apps')?.scope).toBe('own_machines');
    expect(available.get('outside_apps')?.anchor).toBe(MOBILE_TIPS.find((t) => t.id === 'outside_apps')?.anchor);
    expect(groupPages('integrations', available).map((p) => p.page).slice(0, 2)).toEqual(['integrations', 'outside_apps']);
  });

  it('Comandos pesados vem logo depois de Servidores e vale para todas as máquinas do dono', () => {
    const machines = groupPages('machines', availablePages(true, true));
    const at = machines.findIndex((p) => p.page === 'servers');
    expect(machines[at + 1]).toMatchObject({ page: 'heavy_commands', route: '/config/heavy-commands', scope: 'own_machines' });
    expect(searchSettings(m.heavy_role_sandbox(), availablePages(true, true)).some((h) => h.destination.page === 'heavy_commands')).toBe(true);
  });

  it('devolve o grupo Sistema como fallback para Sobre', () => {
    expect(groupOfPage('about')).toBe('system');
    expect(groupOfPage('memory')).toBe('agents');
  });

  it('busca sem acento por título, sub-item, nome do grupo e alias de tutoriais', () => {
    const available = availablePages(true, true);

    const memoryHits = searchSettings(m.dream_title().toLowerCase(), available);
    expect(memoryHits.some((h) => h.destination.page === 'memory' && h.groupTitle === headings.agents())).toBe(true);

    const groupHits = searchSettings(headings.accounts(), available);
    expect(groupHits.some((h) => h.destination.page === 'vault')).toBe(true);

    const tutorialHits = searchSettings(m.tutorials_all(), available);
    expect(tutorialHits.some((h) => h.destination.page === 'about')).toBe(true);

    const accented = new Map(available);
    accented.set('memory', { ...available.get('memory')!, title: () => 'Memória' });
    expect(searchSettings('memoria', accented).some((h) => h.destination.page === 'memory')).toBe(true);

    expect(searchSettings('   ', available)).toEqual([]);
  });
});
