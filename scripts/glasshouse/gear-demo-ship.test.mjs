// gear-demo-ship against a fake IDE broker and a local git remote: it pushes
// the branch, builds it, follows the log, deploys the build and prints the
// host -- and asks for nothing the session grant would not cover.
//
//   node --test scripts/glasshouse/gear-demo-ship.test.mjs

import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SHIP = path.join(HERE, 'gear-demo-ship');
const PROJECT = 'proj-1';
const SECRET = 's3cret';

function git(cwd, ...args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8', env: { ...process.env, GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@t' } }).trim();
}

/** A broker whose window always allows, in front of a fake studio-environments. */
function fakeBroker({ buildFails = false } = {}) {
  const calls = [];
  let polls = 0;
  const studio = (method, p, body) => {
    calls.push(`${method} ${p}`);
    const q = `?project_id=${PROJECT}`;
    if (method === 'POST' && p === `/studio-environments/v1/builds${q}`) {
      const b = JSON.parse(body);
      assert.equal(b.environment_id, 'env-1');
      assert.equal(b.ref, 'feature/x');
      return [202, { build_id: 'studio-b1', run_id: 'r', namespace: 'proj-ns' }];
    }
    if (method === 'GET' && p === `/studio-environments/v1/builds/studio-b1/log${q}`) {
      return [200, { build_id: 'studio-b1', environment: 'dev', namespace: 'proj-ns', steps: [
        { step: 'prepare', state: 'passed', log: 'cloned\nready' },
        { step: 'build', state: polls ? 'passed' : 'running', log: polls ? 'layer 1\nlayer 2' : 'layer 1' },
      ] }];
    }
    if (method === 'GET' && p === `/studio-environments/v1/builds/studio-b1${q}`) {
      polls++;
      if (buildFails) return [200, { build_id: 'studio-b1', status: 'failed', failure_step: 'build', failure: 'no Dockerfile' }];
      return [200, { build_id: 'studio-b1', status: polls > 1 ? 'passed' : 'running', profile: 'prod', product: 'gear-demo', commit: '', chart_ref: 'oci://r/p/charts/gear-demo', chart_version: '0.1.0' }];
    }
    if (method === 'POST' && p === `/studio-environments/v1/deployments${q}`) {
      const d = JSON.parse(body);
      assert.deepEqual(Object.keys(d).sort(), ['build', 'environment_id', 'product', 'profile']);
      assert.equal(d.build, 'studio-b1');
      return [202, { id: 'dep-1', state: 'queued' }];
    }
    if (method === 'GET' && p === `/studio-environments/v1/deployments/dep-1/status${q}`) {
      return [200, { deployment: { id: 'dep-1', state: 'succeeded' }, workloads: [], hosts: ['gear.example.org'], problems: [] }];
    }
    return [403, { error: `the grant does not cover this call: ${method} ${p}` }];
  };
  const server = http.createServer((req, res) => {
    let raw = '';
    req.on('data', c => { raw += c; });
    req.on('end', () => {
      const reply = (status, body) => res.writeHead(status, { 'Content-Type': 'application/json' }).end(body === undefined ? '' : JSON.stringify(body));
      if (req.headers.authorization !== `Bearer ${SECRET}`) return reply(401);
      if (req.method === 'DELETE') { calls.push('revoke'); return reply(204); }
      const body = JSON.parse(raw);
      if (req.url === '/grants') return reply(201, { grant: 'g-1', expires_at: 'soon', approved_by: 'Ada' });
      assert.equal(body.grant, 'g-1');
      const [status, answer] = studio(body.method, body.path, body.body);
      reply(status, answer);
    });
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve({ server, calls, address: `http://127.0.0.1:${server.address().port}#${SECRET}` })));
}

function run(cwd, env) {
  return new Promise(resolve => {
    const child = spawn('bash', [SHIP, 'env-1'], { cwd, env: { ...process.env, ...env } });
    let stdout = '', stderr = '';
    child.stdout.on('data', d => { stdout += d; });
    child.stderr.on('data', d => { stderr += d; });
    child.on('close', code => resolve({ code, stdout, stderr }));
  });
}

async function scenario(options, check) {
  const dir = mkdtempSync(path.join(os.tmpdir(), 'ship-'));
  const broker = await fakeBroker(options);
  try {
    const remote = path.join(dir, 'remote.git');
    const work = path.join(dir, 'work');
    git(dir, 'init', '--bare', '-q', remote);
    git(dir, 'clone', '-q', remote, work);
    git(work, 'checkout', '-q', '-b', 'feature/x');
    writeFileSync(path.join(work, 'f.txt'), 'x');
    git(work, 'add', '.');
    git(work, 'commit', '-q', '-m', 'change');
    const result = await run(work, {
      STUDIO_SESSION_DELEGATE: broker.address,
      STUDIO_WORKSPACE_ID: PROJECT,
      STUDIO_SESSION_API: path.join(HERE, 'studio-session-api'),
    });
    await check(result, broker.calls, { remote, work });
  } finally {
    broker.server.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

test('pushes the branch, builds it in Studio, deploys that build and prints its host', () => scenario({}, (r, calls, { remote, work }) => {
  assert.equal(r.code, 0, r.stderr);
  assert.equal(r.stdout.trim(), 'https://gear.example.org/');
  assert.equal(git(remote, 'rev-parse', 'refs/heads/feature/x'), git(work, 'rev-parse', 'HEAD'), 'the branch is on the remote');
  assert.match(r.stderr, /\[build\] layer 1\n/);
  assert.equal(r.stderr.match(/\[build\] layer 1/g).length, 1, 'a log line is printed once');
  assert.match(r.stderr, /\[build\] layer 2/);
  const q = `?project_id=${PROJECT}`;
  assert.deepEqual(calls.filter(c => !c.includes('/log')), [
    `POST /studio-environments/v1/builds${q}`,
    `GET /studio-environments/v1/builds/studio-b1${q}`,
    `GET /studio-environments/v1/builds/studio-b1${q}`,
    `POST /studio-environments/v1/deployments${q}`,
    `GET /studio-environments/v1/deployments/dep-1/status${q}`,
    'revoke',
  ]);
}));

test('a failed build stops before any deploy, and the grant is revoked', () => scenario({ buildFails: true }, (r, calls) => {
  assert.equal(r.code, 1);
  assert.match(r.stderr, /build studio-b1 failed at build: no Dockerfile/);
  assert.ok(!calls.some(c => c.startsWith('POST /studio-environments/v1/deployments')));
  assert.equal(calls.at(-1), 'revoke');
}));

test('outside a session it says so and calls nothing', async () => {
  const r = await new Promise(resolve => {
    const child = spawn('bash', [SHIP, 'env-1'], { env: { PATH: process.env.PATH, STUDIO_WORKSPACE_ID: PROJECT } });
    let stderr = '';
    child.stderr.on('data', d => { stderr += d; });
    child.on('close', code => resolve({ code, stderr }));
  });
  assert.equal(r.code, 1);
  assert.match(r.stderr, /no STUDIO_SESSION_DELEGATE/);
});
