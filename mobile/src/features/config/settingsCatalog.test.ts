import { describe, expect, it } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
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
    const available = availablePages(true);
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
    const available = availablePages(true);
    expect(pageScopeSubtitle(available.get('sessions')!.scope, 'srv')).toBe(m.native_settings_scope_own_machines());
    expect(pageScopeSubtitle(available.get('assistant')!.scope, 'srv')).toBe(m.native_settings_scope_assistant_server());
    expect(pageScopeSubtitle(available.get('connect')!.scope, 'srv')).toBe(m.native_settings_scope_connect_account());
    expect(pageScopeSubtitle(available.get('servers')!.scope, 'srv')).toBe(m.native_settings_scope_saved_machines());
    expect(pageScopeSubtitle(available.get('general')!.scope, 'srv')).toBe(m.native_settings_scope_device());
    expect(pageScopeSubtitle(available.get('accounts')!.scope, 'srv')).toBe(m.config_modal_em({ nome: 'srv' }));
  });

  it('oculta Atualizações e Manual quando docsVisible é falso', () => {
    const withoutDocs = availablePages(false);
    expect(withoutDocs.has('updates')).toBe(false);
    expect(withoutDocs.has('manual')).toBe(false);
    expect(withoutDocs.has('about')).toBe(true);
  });

  it('devolve o grupo Sistema como fallback para Sobre', () => {
    expect(groupOfPage('about')).toBe('system');
    expect(groupOfPage('memory')).toBe('agents');
  });

  it('busca sem acento por título, sub-item, nome do grupo e alias de tutoriais', () => {
    const available = availablePages(true);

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
