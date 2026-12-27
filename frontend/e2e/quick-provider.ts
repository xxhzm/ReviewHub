import { createHash, createHmac, randomBytes } from 'node:crypto';
import { createServer, type IncomingMessage } from 'node:http';

const random = () => randomBytes(24).toString('hex');
export const accessId = random(),
  accessSecret = random(),
  clientSecret = random();
export const clientId = 'browser-oauth-app';
export const origin = process.env.E2E_QUICK!;
const site = process.env.E2E_URL!;
const callback = site + '/api/v1/auth/github/callback';
export const sms = new Map<string, string>();
const grants = new Map<string, { challenge: string; scope: string }>();
const tokens = new Map<string, string>();
export let emailRequests = 0;
export const identity = { id: 101, login: 'browser-test', email: 'github@example.test', deny: false };

function validSignature(req: IncomingMessage, url: URL) {
  const headers = [
    'host',
    'x-acs-action',
    'x-acs-content-sha256',
    'x-acs-date',
    'x-acs-signature-nonce',
    'x-acs-version',
  ];
  const signed = headers.join(';');
  const canonical = [
    'POST',
    '/',
    url.search.slice(1),
    ...headers.map((name) => name + ':' + req.headers[name]),
    '',
    signed,
    createHash('sha256').digest('hex'),
  ].join('\n');
  const input = 'ACS3-HMAC-SHA256\n' + createHash('sha256').update(canonical).digest('hex');
  const value = createHmac('sha256', accessSecret).update(input).digest('hex');
  return (
    req.headers.authorization ===
    'ACS3-HMAC-SHA256 Credential=' + accessId + ',SignedHeaders=' + signed + ',Signature=' + value
  );
}

// Only protocol peers. ReviewHub itself handles all API requests, state, codes and accounts.
export async function startProvider() {
  for (const url of [origin, site, process.env.E2E_MAIL!]) {
    if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(url)) throw new Error('Use the disposable loopback harness');
  }
  const server = createServer(async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('Content-Type', 'application/json');
    function json(data: unknown) {
      res.end(JSON.stringify(data));
    }
    try {
      const url = new URL(req.url!, origin);
      const query = url.searchParams;
      const path = url.pathname;
      if (url.origin !== origin || req.headers.host !== url.host) throw new Error();
      if (
        req.method === 'POST' &&
        path === '/' &&
        validSignature(req, url) &&
        req.headers['x-acs-action'] === 'SendSms' &&
        req.headers['x-acs-version'] === '2017-05-25' &&
        query.get('SignName') === '评审测试' &&
        query.get('TemplateCode') === 'SMS_100001'
      ) {
        const phone = query.get('PhoneNumbers')!;
        const code = JSON.parse(query.get('TemplateParam')!).pin;
        if (!/^1\d{10}$/.test(phone) || !/^\d{6}$/.test(code)) throw new Error();
        sms.set(phone, code);
        return json({ Code: 'OK' });
      }
      if (
        req.method === 'GET' &&
        path === '/login/oauth/authorize' &&
        query.get('client_id') === clientId &&
        query.get('redirect_uri') === callback &&
        query.get('code_challenge_method') === 'S256' &&
        query.get('code_challenge') &&
        query.get('state')
      ) {
        const redirect = new URL(callback);
        redirect.searchParams.set('state', query.get('state')!);
        if (identity.deny) redirect.searchParams.set('error', 'access_denied');
        else {
          const code = random();
          grants.set(code, { challenge: query.get('code_challenge')!, scope: query.get('scope') || '' });
          redirect.searchParams.set('code', code);
        }
        res.writeHead(302, { Location: redirect.href });
        return res.end();
      }
      if (req.method === 'POST' && path === '/login/oauth/access_token') {
        let body = '';
        for await (const chunk of req) {
          body += chunk;
          if (body.length > 4096) throw new Error();
        }
        const form = new URLSearchParams(body);
        const code = form.get('code')!;
        const grant = grants.get(code);
        grants.delete(code);
        if (
          !grant ||
          form.get('client_id') !== clientId ||
          form.get('client_secret') !== clientSecret ||
          form.get('redirect_uri') !== callback ||
          req.headers.accept !== 'application/json' ||
          grant.challenge !== createHash('sha256').update(form.get('code_verifier')!).digest('base64url')
        )
          throw new Error();
        const token = random();
        tokens.set('Bearer ' + token, grant.scope);
        return json({ access_token: token, token_type: 'bearer' });
      }
      const scope = tokens.get(req.headers.authorization!);
      if (req.method === 'GET' && scope !== undefined) {
        if (path === '/user') return json({ id: identity.id, login: identity.login });
        if (path === '/user/emails' && scope.includes('user:email')) {
          emailRequests++;
          return json([{ email: identity.email, verified: true, primary: true }]);
        }
      }
    } catch {
      // Never include requests, headers, codes or provider errors in test output.
    }
    res.writeHead(400);
    res.end();
  });
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(Number(new URL(origin).port), '127.0.0.1', resolve);
  });
  return () => {
    server.close();
    server.closeAllConnections();
    sms.clear();
    grants.clear();
    tokens.clear();
  };
}
