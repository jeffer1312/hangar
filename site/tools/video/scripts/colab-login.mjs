import { execFileSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { colabHome } from './colab.mjs';

// Mesmos escopos que a CLI do Colab pede no login dela.
const scopes = [
  'openid', 'https://www.googleapis.com/auth/userinfo.profile', 'https://www.googleapis.com/auth/userinfo.email',
  'https://www.googleapis.com/auth/cloud-platform', 'https://www.googleapis.com/auth/colaboratory',
  'https://www.googleapis.com/auth/drive.file',
];

const name = process.argv[2];
if (!/^[a-z0-9][a-z0-9-]*$/.test(name ?? '')) {
  throw new Error('Use: npm run colab-login -- <nome-da-conta> (letras minúsculas, números e hífen)');
}

// O cliente OAuth público vem da própria CLI instalada, não do repositório.
const colab = realpathSync(execFileSync('sh', ['-c', 'command -v colab']).toString().trim());
const [python, ...pythonArgs] = readFileSync(colab, 'utf8').split('\n')[0].replace(/^#!/, '').trim().split(/\s+/);
const config = JSON.parse(execFileSync(python, [...pythonArgs, '-c',
  "from importlib import resources; print(resources.files('colab_cli').joinpath('oauth_config.json').read_text())",
]).toString()).installed;

const verifier = randomBytes(48).toString('base64url');
const state = randomBytes(16).toString('hex');
const server = createServer();
await new Promise(done => server.listen(0, '127.0.0.1', done));
const redirect = `http://127.0.0.1:${server.address().port}/`;
const url = new URL(config.auth_uri);
url.search = new URLSearchParams({
  client_id: config.client_id, redirect_uri: redirect, response_type: 'code', scope: scopes.join(' '),
  access_type: 'offline', prompt: 'consent select_account', state,
  code_challenge: createHash('sha256').update(verifier).digest('base64url'), code_challenge_method: 'S256',
});
console.log('Abra no navegador e aprove com a conta Google do Colab:\n' + url);

const code = await new Promise((done, fail) => {
  const timer = setTimeout(() => fail(new Error('Login não concluído em 10 minutos')), 600000);
  server.on('request', (request, response) => {
    const params = new URL(request.url, redirect).searchParams;
    if (params.get('state') !== state) {
      response.writeHead(400).end();
      return;
    }
    clearTimeout(timer);
    response.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8' })
      .end(params.get('code') ? 'Conta conectada. Pode fechar esta aba.' : 'Login recusado.');
    params.get('code') ? done(params.get('code')) : fail(new Error('Login recusado: ' + params.get('error')));
  });
}).finally(() => server.close());

const response = await fetch(config.token_uri, {
  method: 'POST',
  body: new URLSearchParams({
    code, client_id: config.client_id, client_secret: config.client_secret, redirect_uri: redirect,
    grant_type: 'authorization_code', code_verifier: verifier,
  }),
});
const token = await response.json().catch(() => ({}));
if (!response.ok || !token.refresh_token) throw new Error(`Google recusou o login (HTTP ${response.status})`);
const dir = join(colabHome(), name);
mkdirSync(dir, { recursive: true, mode: 0o700 });
writeFileSync(join(dir, 'adc.json'), JSON.stringify({
  type: 'authorized_user', client_id: config.client_id, client_secret: config.client_secret,
  refresh_token: token.refresh_token,
}), { mode: 0o600 });
let email = '';
try {
  email = ` (${JSON.parse(Buffer.from(token.id_token.split('.')[1], 'base64url')).email})`;
} catch {
  // O e-mail só confirma qual conta entrou; a credencial já está gravada.
}
console.log(`Conta ${name} pronta${email}. As credenciais ficaram fora do repositório.`);
