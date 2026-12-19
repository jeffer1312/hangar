import type { IntegrationPreset, IntegrationView } from '@hangar/core';
import { OneClickIntegrationAnimation } from './OneClickIntegrationAnimation';
import * as m from '@hangar/core/src/paraglide/messages';

// `slack-um-clique`: a conta conectada mostra o time e o usuário.
const SLACK: IntegrationPreset = {
  id: 'slack-app',
  name: m.news_demo_slack(),
  category: 'productivity',
  description: m.news_slack_app_description(),
  url: 'https://slack.com',
  url_editable: false,
  auth_kind: 'oauth_hangar_app',
  default_scopes: [],
  requires_loopback_redirect: false,
  brand: { icon: 'slack', color: '#4A154B' },
};

const CONNECTED: IntegrationView = {
  id: 'slack-app',
  name: m.news_demo_slack(),
  preset: 'slack-app',
  enabled: true,
  transport: { kind: 'builtin', service: 'slack' },
  auth: { kind: 'oauth_hangar_app' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 0,
  updated_at: 0,
  status: 'ready',
  brand: { icon: 'slack', color: '#4A154B' },
  account_label: m.news_demo_slack_account(),
};

export function SlackAppAnimation({ width }: { width: number }) {
  return (
    <OneClickIntegrationAnimation
      width={width}
      preset={SLACK}
      connected={CONNECTED}
      warning={m.integrations_slack_app_warning()}
      minHeight={330}
    />
  );
}
