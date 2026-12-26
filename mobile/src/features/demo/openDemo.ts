import { useServers } from '../../stores/servers';
import { DEMO_BASE_URL, DEMO_TOKEN } from '../../net/demo';
import * as m from '@hangar/core/src/paraglide/messages';

export function openDemo(router: { replace(href: '/'): void }) {
  useServers.getState().add({ baseUrl: DEMO_BASE_URL, token: DEMO_TOKEN, label: m.mobile_demo_server() });
  router.replace('/');
}
