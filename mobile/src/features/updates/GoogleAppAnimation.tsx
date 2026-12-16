import type { IntegrationPreset, IntegrationView } from '@hangar/core';
import { OneClickIntegrationAnimation } from './OneClickIntegrationAnimation';
import * as m from '@hangar/core/src/paraglide/messages';

// `google-um-clique`: o Gmail de um clique, com o e-mail da conta conectada.
const GMAIL: IntegrationPreset = {
  id: 'google-gmail-app',
  name: m.news_demo_gmail(),
  category: 'productivity',
  description: m.news_google_app_description(),
  url: 'https://gmailmcp.googleapis.com/mcp/v1self',
  url_editable: false,
  auth_kind: 'oauth_hangar_app',
  default_scopes: [],
  requires_loopback_redirect: true,
  brand: { icon: 'gmail', color: '#EA4335' },
};

const CONNECTED: IntegrationView = {
  id: 'google-gmail-app',
  name: m.news_demo_gmail(),
  preset: 'google-gmail-app',
  enabled: true,
  transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1self', header_names: [] },
  auth: { kind: 'oauth_hangar_app' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 0,
  updated_at: 0,
  status: 'ready',
  brand: { icon: 'gmail', color: '#EA4335' },
  account_label: m.news_demo_gmail_account(),
};

export function GoogleAppAnimation({ width }: { width: number }) {
  // Mais alto que o do Slack: o aviso do Google é longo.
  return (
    <OneClickIntegrationAnimation
      width={width}
      preset={GMAIL}
      connected={CONNECTED}
      warning={m.integrations_google_app_warning()}
      minHeight={380}
    />
  );
}
