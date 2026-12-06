import { describe, expect, it } from 'vitest';
import { buildWebhookCurl, type CapturedWebhookRequest } from './webhooks';

describe('buildWebhookCurl', () => {
  it('monta comando curl preservando assinatura e corpo cru e removendo host/content-length', () => {
    const req: CapturedWebhookRequest = {
      id: 'req_0001',
      webhook_id: 'whid_abc',
      received_at_ms: 1_700_000_000_000,
      method: 'POST',
      subpath: '/events',
      target_url: 'http://127.0.0.1:3000/api/webhooks/stripe/events',
      status: 200,
      duration_ms: 42,
      is_replay: false,
      request_headers: [
        ['host', 'casa--hook.acme.hangar.dev.br'],
        ['content-length', '24'],
        ['stripe-signature', "t=1,v1='abc'"],
        ['content-type', 'application/json'],
      ],
      request_body: '{"type":"invoice.paid"}',
      request_body_is_binary: false,
      request_body_truncated: false,
      request_size: 23,
      response_headers: [],
      response_body: 'ok',
      response_body_is_binary: false,
      response_body_truncated: false,
      response_size: 2,
    };

    const cmd = buildWebhookCurl(req);
    expect(cmd).toContain("curl -X 'POST' \\\n  'http://127.0.0.1:3000/api/webhooks/stripe/events'");
    expect(cmd).not.toContain('host:');
    expect(cmd).not.toContain('content-length:');
    expect(cmd).toContain("stripe-signature: t=1,v1='\\''abc'\\''");
    expect(cmd).toContain(`--data-raw '{"type":"invoice.paid"}'`);

    const injected = buildWebhookCurl({ ...req, method: 'GET&whoami&' });
    expect(injected).toContain("curl -X 'GET&whoami&'");
  });
});
