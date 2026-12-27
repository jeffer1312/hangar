import { createElement, type ReactNode } from 'react';
import { vi } from 'vitest';
import type { IntegrationView } from '@hangar/core';

// Precisa ser o primeiro import do teste: os dublês têm de existir antes de a tela carregar.
vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('../features/config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../features/machines/parts', () => ({
  MachineSheet: ({ title, children }: { title: string; children: ReactNode }) =>
    createElement('section', { 'aria-label': title }, children),
  Notice: ({ text }: { text: string }) => (text ? createElement('div', { role: 'alert' }, text) : null),
}));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => createElement('i', { 'data-icon': name }), isIconName: () => true }));

export const gmail = (extra: Partial<IntegrationView> = {}): IntegrationView => ({
  id: 'gmail',
  name: 'Gmail',
  preset: null,
  enabled: true,
  transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1', header_names: [] },
  auth: { kind: 'oauth_dcr' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 1,
  updated_at: 1,
  status: 'ready',
  ...extra,
});
