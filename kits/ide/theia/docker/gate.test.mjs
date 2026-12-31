import assert from 'node:assert/strict';
import './materialize-workspace.test.mjs';
import './clone-sources.test.mjs';
import './git-credentials.test.mjs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import vm from 'node:vm';

const entrypoint = await readFile(new URL('./entrypoint.sh', import.meta.url), 'utf8');
const match = entrypoint.match(/cat > \/tmp\/gate\.js <<'GATE'\r?\n([\s\S]*?)\r?\nGATE/);
assert.ok(match, 'entrypoint must contain the generated session gate');

const directory = await mkdtemp(path.join(os.tmpdir(), 'studio-gate-test-'));
const gatePath = path.join(directory, 'gate.cjs');
await writeFile(gatePath, match[1], 'utf8');

const token = 'integration-test-token';
const child = spawn(process.execPath, [gatePath], {
  env: {
    ...process.env,
    STUDIO_SESSION_TOKEN: token,
    STUDIO_IDE_GATE_KEY: 'integration-gate-key',
    STUDIO_GATEWAY_URL: '',
    STUDIO_IDE_CONTROL_PORT: '3005',
    STUDIO_WORKSPACE_ID: '4f833466-15b5-5a9b-9091-7f93000e8c0f',
    THEIA_WEBVIEW_EXTERNAL_ENDPOINT: '{{hostname}}',
  },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let gateStderr = '';
child.stderr.on('data', (chunk) => {
  gateStderr += chunk;
});
const gateExited = new Promise((resolve) => child.once('exit', resolve)).then((code) => {
  throw new Error(`the gate exited (${code}):\n${gateStderr}`);
});
gateExited.catch(() => {});

const request = (requestPath, headers = {}, method = 'GET') =>
  new Promise((resolve, reject) => {
    const req = http.request(
      {
        hostname: '127.0.0.1',
        port: 3003,
        path: requestPath,
        headers,
        method,
      },
      (response) => {
        const chunks = [];
        response.on('data', (chunk) => chunks.push(chunk));
        response.on('end', () =>
          resolve({ response, body: Buffer.concat(chunks).toString('utf8') }),
        );
      },
    );
    req.on('error', reject);
    req.end();
  });

try {
  let response;
  for (let attempt = 0; attempt < 40; attempt += 1) {
    try {
      ({ response } = await request(`/?token=${encodeURIComponent(token)}`));
      break;
    } catch (error) {
      if (attempt === 39) throw error;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }

  assert.equal(response.statusCode, 302);
  assert.equal(response.headers.location, './');
  // One cookie name per workspace, so a second project's IDE in the same
  // browser does not replace this one's cookie.
  assert.match(
    String(response.headers['set-cookie']),
    /^studio_session_token_4f83346615b55a9b90917f93000e8c0f=/,
  );

  const cookie = String(response.headers['set-cookie']).split(';', 1)[0];
  const shared = await request('/', { Cookie: `studio_session_token=${token}` });
  assert.equal(shared.response.statusCode, 403, 'the shared cookie name no longer opens a workspace session');
  // The page a stale tab reloads onto: it waits for the portal in a frame and
  // goes to the portal on its own.
  assert.match(String(shared.response.headers['cache-control']), /no-store/);
  assert.match(shared.body, /403 — session token required/);
  assert.match(shared.body, /location\.replace\("\/"\)/);
  new vm.Script(shared.body.match(/<script>([\s\S]*)<\/script>/)[1]);

  // A stale cookie (the session was relaunched with a new token) is told
  // apart from every other refusal, where the page can hear it.
  const stale = `${cookie.split('=', 1)[0]}=a-token-from-before-the-relaunch`;
  const expired = (answer, what) => {
    assert.equal(answer.response.statusCode, 401, what);
    assert.equal(answer.response.headers['x-studio-session'], 'expired', what);
    assert.match(String(answer.response.headers['cache-control']), /no-store/, what);
  };
  expired(await request('/__studio_session_check__', { Cookie: stale }), 'the check, stale');
  expired(await request('/__studio_session_check__'), 'the check, no cookie');
  const polling = await request('/socket.io/?EIO=4&transport=polling&t=abc', { Cookie: stale });
  expired(polling, 'socket.io polling');
  assert.equal(JSON.parse(polling.body).error, 'session_expired');
  const fresh = await request('/__studio_session_check__', { Cookie: cookie });
  assert.equal(fresh.response.statusCode, 204, 'the check passes with the current cookie');
  const watch = await request('/__studio_session_watch__.js');
  assert.equal(watch.response.statusCode, 200, 'the watch script needs no cookie');
  assert.match(String(watch.response.headers['content-type']), /javascript/);
  assert.match(watch.body, /fetch\("__studio_session_check__"/);
  assert.match(watch.body, /X-Studio-Session/);
  assert.match(watch.body, /location\.replace\("\.\/"\)/);
  assert.doesNotMatch(watch.body, new RegExp(token), 'the watch script holds no token');
  new vm.Script(watch.body);
  console.log('session gate tells a stale cookie apart and serves the watch script');
  const readiness = await request('/__studio_session_ready__');
  assert.equal(readiness.response.statusCode, 204);

  // There is deliberately no Theia process on port 3004 in this integration
  // test. The authenticated request therefore exercises the normal boot gap:
  // it must receive our non-cacheable splash as HTTP 200 so a CDN cannot
  // replace it with a generic Bad Gateway page.
  const starting = await request('/', { Cookie: cookie });
  assert.equal(starting.response.statusCode, 200);
  assert.match(String(starting.response.headers['cache-control']), /no-store/);
  assert.match(starting.body, /Constructor Studio is starting the IDE/);
  console.log('session gate keeps redirect and IDE boot splash CDN-safe');

  // The control API needs no cookie (the IDE side checks its own token):
  // v1 goes to the IDE on 3004 as before, v2 to the control port the session
  // names (a VS Code session's studio-bridge extension), ADR-0080 §4.
  const indexEncodings = [];
  const answering = (port, name) => {
    const server = http.createServer((req, res) => {
      if (name === 'ide' && (req.url === '/' || req.url === '/index.html')) {
        indexEncodings.push(req.headers['accept-encoding'] ?? null);
        res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', ETag: '"theia"' });
        return res.end('<!DOCTYPE html><html><head><title>Theia</title></head><body>ide</body></html>');
      }
      if (name === 'ide' && req.url === '/bundle.js') {
        res.writeHead(200, { 'Content-Type': 'text/javascript' });
        return res.end('</head>');
      }
      if (name === 'ide' && req.url === '/webview/service-worker.js') {
        res.writeHead(200, { 'Content-Type': 'text/javascript' });
        return res.end('self.addEventListener("fetch", () => {});');
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ by: name, url: req.url, token: req.headers['x-cfs-ide-token'] ?? null, gate: req.headers['x-studio-ide-gate'] ?? null }));
    });
    return new Promise((resolve) => server.listen(port, '127.0.0.1', () => resolve(server)));
  };
  const down = await request('/internal/ide/v2/getRuntimeStatus');
  assert.equal(down.response.statusCode, 503, 'a control call to a control port nobody holds is a 503, not the splash');
  assert.match(down.body, /not answering/);
  const ide = await answering(3004, 'ide');
  const bridge = await answering(3005, 'bridge');
  try {
    const worker = await request('/webview/service-worker.js', { 'Service-Worker': 'script' });
    assert.equal(worker.response.statusCode, 200, 'the same-origin worker can register without a cookie');
    assert.equal(worker.response.headers['content-type'], 'text/javascript');
    assert.match(worker.body, /self\.addEventListener/);
    for (const route of ['/webview/index.html', '/webview/theia-resource/workspace/README.md', '/studio-api/ide']) {
      assert.equal((await request(route)).response.statusCode, 403, `${route} still needs a session`);
    }
    assert.equal((await request('/webview/service-worker.js', {}, 'POST')).response.statusCode, 403);
    const v1 = await request('/internal/theia/v1/getRuntimeStatus');
    assert.equal(v1.response.statusCode, 200);
    assert.equal(JSON.parse(v1.body).by, 'ide');
    // Everything forwarded carries the gate's key, the one the IDE waits for,
    // and a key a client sends is replaced, never passed on.
    assert.equal(JSON.parse(v1.body).gate, 'integration-gate-key');
    const v2 = await request('/internal/ide/v2/getRuntimeStatus', { 'X-CFS-Ide-Token': 'abc', 'X-Studio-Ide-Gate': 'a-guess' });
    assert.equal(v2.response.statusCode, 200);
    assert.deepEqual(JSON.parse(v2.body), { by: 'bridge', url: '/internal/ide/v2/getRuntimeStatus', token: 'abc', gate: 'integration-gate-key' });
    // Theia's index page takes the watch script, asked for uncompressed;
    // nothing else is touched.
    const index = await request('/', { Cookie: cookie, 'Accept-Encoding': 'gzip, br' });
    assert.equal(index.response.statusCode, 200);
    assert.equal(
      index.body,
      '<!DOCTYPE html><html><head><title>Theia</title><script src="__studio_session_watch__.js"></script></head><body>ide</body></html>',
    );
    assert.equal(Number(index.response.headers['content-length']), Buffer.byteLength(index.body));
    assert.deepEqual(indexEncodings, [null], 'the index is asked for uncompressed');
    const asset = await request('/bundle.js', { Cookie: cookie, 'Accept-Encoding': 'gzip' });
    assert.equal(asset.body, '</head>', 'other responses pass through untouched');
    const page = await request('/internal/ide/v3/getRuntimeStatus');
    assert.equal(page.response.statusCode, 403, 'only the two control paths skip the cookie');
  } finally {
    await new Promise((resolve) => ide.close(resolve));
    await new Promise((resolve) => bridge.close(resolve));
  }
  console.log('session gate passes control v1 to the IDE and v2 to the control port');

  // A closed tab ends the IDE websocket while Theia is still writing to it.
  // On a stand that killed the gate with an unhandled EPIPE, and the session
  // stayed unreachable until it was recreated.
  const upgrades = [];
  const upstream = net.createServer((socket) => {
    socket.on('error', () => {});
    socket.once('data', (chunk) => upgrades.push(String(chunk)));
    const timer = setInterval(() => socket.write('x'.repeat(64 * 1024)), 1);
    socket.on('close', () => clearInterval(timer));
  });
  await new Promise((resolve) => upstream.listen(3004, '127.0.0.1', resolve));
  try {
    const denied = await new Promise((resolve, reject) => {
      let answer = '';
      const client = net.connect(3003, '127.0.0.1', () => {
        client.write(
          'GET /socket.io/?EIO=4&transport=websocket HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\n' +
            `Upgrade: websocket\r\nCookie: ${stale}\r\n\r\n`,
        );
      });
      client.on('error', reject);
      client.on('data', (chunk) => {
        answer += chunk;
      });
      client.once('close', () => resolve(answer));
      client.setTimeout(5000, () => client.destroy(new Error('no upgrade response')));
    });
    assert.match(denied, /^HTTP\/1\.1 401 /, 'upgrades still need a session cookie');
    assert.match(denied, /X-Studio-Session: expired/, 'and a stale one is refused as expired');
    for (let round = 0; round < 5; round += 1) {
      const dropped = new Promise((resolve, reject) => {
        const client = net.connect(3003, '127.0.0.1', () => {
          client.write(
            'GET /services HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\n' +
              `Upgrade: websocket\r\nX-Studio-Ide-Gate: a-guess\r\nCookie: ${cookie}\r\n\r\n`,
          );
        });
        client.on('error', () => {});
        client.once('data', () => {
          client.resetAndDestroy();
          setTimeout(resolve, 100);
        });
        setTimeout(() => reject(new Error('no upgrade traffic')), 5000).unref();
      });
      await Promise.race([dropped, gateExited]);
    }
    assert.ok(upgrades.length > 0, 'the upgrades reached the IDE');
    for (const upgrade of upgrades) {
      assert.match(upgrade, /\r\nx-studio-ide-gate: integration-gate-key\r\n/, 'an upgrade carries the gate key');
      assert.equal(upgrade.match(/x-studio-ide-gate:/gi).length, 1, 'only the gate key, once');
    }
    const after = await Promise.race([request('/__studio_session_ready__'), gateExited]);
    assert.equal(after.response.statusCode, 204, 'the gate survives a dropped websocket');
    assert.equal(child.exitCode, null, 'the gate process is still running');
  } finally {
    await new Promise((resolve) => upstream.close(resolve));
  }
  console.log('session gate survives a websocket the browser drops mid-stream');
} finally {
  if (child.exitCode === null && child.signalCode === null) {
    child.kill('SIGTERM');
    await new Promise((resolve) => child.once('exit', resolve));
  }
  await rm(directory, { recursive: true, force: true });
}

// The session token stays with the gate: what the entrypoint starts after the gate (the sources' clone, Orca, the
// IDE) gets STUDIO_HOSTED_SESSION=1 in its place, and the token's SHA-256 for the filters, never the token.
{
  const handOff = entrypoint.match(/\nnode \/tmp\/gate\.js &\n([\s\S]*?)\n# ── Sources/);
  assert.ok(handOff, 'the entrypoint starts the gate, then hands the session over before the sources');
  assert.ok(entrypoint.indexOf(handOff[1]) < entrypoint.indexOf('exec npm --prefix /app/browser-app run start'),
    'before the IDE starts');
  const after = (env) => {
    const run = spawnSync('bash', ['-c', `set -euo pipefail\n${handOff[1]}\nenv`], { env: { PATH: process.env.PATH, ...env }, encoding: 'utf8' });
    assert.equal(run.status, 0, run.stderr);
    return Object.fromEntries(run.stdout.trim().split('\n').map((line) => [line.slice(0, line.indexOf('=')), line.slice(line.indexOf('=') + 1)]));
  };
  const hosted = after({ STUDIO_SESSION_TOKEN: 'session-token-value' });
  assert.equal(hosted.STUDIO_SESSION_TOKEN, undefined);
  assert.equal(hosted.STUDIO_HOSTED_SESSION, '1');
  assert.equal(hosted.STUDIO_SESSION_GATE_SHA256, createHash('sha256').update('session-token-value').digest('hex'));
  assert.ok(!Object.values(hosted).some((value) => value.includes('session-token-value')));
  const local = after({});
  assert.equal(local.STUDIO_HOSTED_SESSION, undefined);
  assert.equal(local.STUDIO_SESSION_GATE_SHA256, undefined);
  console.log('session token stays with the gate; what starts after it is told the session is hosted');
}
