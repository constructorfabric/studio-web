#!/usr/bin/env node
// The proof that the core runs with every kit off (docs/design/core-names-no-kit.md):
// boot the backend on the Postgres profile with STUDIO_EDITION=studio
// STUDIO_KITS_ENABLED=none and check that
//
//   1. no kit gear starts: each kit gear says in the log that it does not
//      start, and no kit's REST domain answers;
//   2. MCP `tools/list` holds only core tools;
//   3. the core's routes answer (organizations, projects, connectors, the kit
//      catalogue, events, sessions, the person);
//   4. the log has no error;
//   5. an organization made after boot has none of a kit's model (no type or
//      field of origin `kit`, no `shows` tab onto a kit's type), and the
//      connector provider list names no kit's provider (ADR-0079 wave 12).
//      Where the installation does not let the token make an organization,
//      the platform's own model is read instead, and the proof says so.
//
// The kit vocabulary is read from the kits themselves (kits/*/kit.json, the
// kit crates' `#[toolkit::gear(name = …)]`), as the ratchets read it. Every
// failure is printed with what was expected and what came back, and the exit
// status is 1 when any check failed. CI runs it as a blocking step of
// test-backend (wave 7 of the doc), and the step summary says how it went.
//
// Usage, from the repository root, with Docker and a built backend
// (`cargo build --features theia-bridge` in studio-backend):
//
//   node scripts/core-boot-proof.mjs
//
// Environment:
//   STUDIO_BACKEND_BIN   the binary (default studio-backend/target/debug/studio-backend)
//   CORE_PROOF_PG_IMAGE  the PostgreSQL image (default: the published graph-postgres,
//                        built from studio-backend/docker/graph-postgres when it
//                        cannot be pulled)
//   CORE_PROOF_BOOT_SECS how long to wait for /cf/health (default 240)
//   CORE_PROOF_PG_EXTERNAL=1  use a PostgreSQL already listening on 127.0.0.1:5433
//                        (user studio) instead of starting one in Docker

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const BACKEND = path.join(ROOT, 'studio-backend');
const BIN = process.env.STUDIO_BACKEND_BIN ?? path.join(BACKEND, 'target', 'debug', 'studio-backend');
const PREFIX = (process.env.IMAGE_PREFIX ?? 'ghcr.io/constructorfabric/studio-web').toLowerCase();
const PG_IMAGE = process.env.CORE_PROOF_PG_IMAGE ?? `${PREFIX}/graph-postgres:infra-latest`;
const PG_NAME = 'core-boot-proof-pg';
const BASE = 'http://127.0.0.1:8090/cf';
const TOKEN = 'studio-admin-token'; // config/postgres.yaml's static admin token
const BOOT_SECS = Number(process.env.CORE_PROOF_BOOT_SECS ?? 240);
const LOG = path.join(BACKEND, 'logs', 'core-boot-proof.log');
const PG_EXTERNAL = process.env.CORE_PROOF_PG_EXTERNAL === '1';

const env = {
  ...process.env,
  STUDIO_EDITION: 'studio',
  STUDIO_KITS_ENABLED: 'none',
  STUDIO_PG_PASSWORD: process.env.STUDIO_PG_PASSWORD ?? 'studio',
  STUDIO_EMBEDDING_PROVIDER: 'fake',
};

const failures = [];
const fail = (check, what) => {
  failures.push(`${check}: ${what}`);
  console.log(`  FAIL ${what}`);
};
const pass = (what) => console.log(`  ok   ${what}`);
const section = (title) => console.log(`\n== ${title}`);

// ── The kits' vocabulary ──────────────────────────────────────────────────

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p, out);
    else out.push(p);
  }
  return out;
}

/** Rust source without its line comments, where docs show `#[toolkit::gear(name = "…")]`. */
const withoutComments = (text) => text.replace(/^\s*\/\/.*$/gm, '');

function kitVocabulary() {
  const kits = [];
  const kitsDir = path.join(ROOT, 'kits');
  const manifests = fs
    .readdirSync(kitsDir)
    .map((s) => path.join(kitsDir, s, 'kit.json'))
    .filter((f) => fs.existsSync(f));
  for (const f of walk(path.join(BACKEND, 'src', 'kit_registry', 'builtin'))) {
    if (f.endsWith('.kit.json')) manifests.push(f);
  }
  for (const file of manifests) {
    const kit = JSON.parse(fs.readFileSync(file, 'utf8'));
    const gears = new Set();
    const tools = new Set();
    const reads = [];
    for (const g of kit.gears ?? []) {
      if (g.gear) gears.add(g.gear);
      for (const t of g.mcp_tools ?? []) tools.add(t);
    }
    for (const t of kit.mcp_tools ?? []) if (t.name) tools.add(t.name);
    for (const r of kit.permissions?.reads ?? []) {
      const [method, p] = r.split(/\s+/);
      if (method === 'GET' && p?.startsWith('/') && !p.includes('{')) reads.push(p);
    }
    // The gears its crate declares, outside tests.
    const backend = path.join(path.dirname(file), 'backend', 'src');
    for (const src of walk(backend).filter((p) => p.endsWith('.rs') && !/tests?\.rs$/.test(p))) {
      const text = withoutComments(fs.readFileSync(src, 'utf8')).split('#[cfg(test)]')[0];
      for (const m of text.matchAll(/#\[toolkit::gear\([^\]]*?name = "([^"]+)"/g)) gears.add(m[1]);
    }
    const types = new Set();
    for (const t of kit.model?.types ?? []) {
      const id = t.id ?? t.name;
      // A project type derives the core's Project.
      if (id && id !== 'project') types.add(id);
    }
    const { providers, instances } = kitProviders(backend);
    kits.push({ slug: kit.slug, gears, tools, reads, types, providers, instances });
  }
  return kits;
}

/**
 * The connector providers a kit's crate registers, as the frontend's names
 * ratchet reads them (shellNamesNoKit.test.ts), lighter: a driver's
 * `fn provider` literal, a constant of the crate it names, and the ids a
 * driver whose id is data lists in `CONFIGURED_PROVIDERS`; and every
 * connector plugin instance id the crate names.
 */
function kitProviders(backend) {
  const sources = walk(backend)
    .filter((p) => p.endsWith('.rs') && !/tests?\.rs$/.test(p))
    .map((p) => withoutComments(fs.readFileSync(p, 'utf8')).split('#[cfg(test)]')[0]);
  // A constant may come from the ports (`studio_kit_ports::…::PROVIDER`).
  const ports = walk(path.join(BACKEND, 'crates', 'studio-kit-ports', 'src'))
    .filter((p) => p.endsWith('.rs'))
    .map((p) => withoutComments(fs.readFileSync(p, 'utf8')));
  const all = [...sources, ...ports].join('\n');
  const constant = (name) => {
    const literal = new RegExp(`const ${name}: &str = "([a-z0-9_-]+)"`).exec(all)?.[1];
    if (literal) return literal;
    const via =
      new RegExp(`const ${name}: &str = (?:[a-z_]+::)+([A-Z][A-Z0-9_]*);`).exec(all)?.[1] ??
      new RegExp(`use (?:[a-z_]+::)+([A-Z][A-Z0-9_]*) as ${name};`).exec(all)?.[1];
    return via && via !== name ? constant(via) : undefined;
  };
  const idOf = (body) => /^"([a-z0-9_-]+)"$/.exec(body)?.[1] ?? constant(body.split('::').pop());
  const providers = new Set();
  const instances = new Set();
  for (const text of sources) {
    for (const m of text.matchAll(/"(gts\.[^"]*~cf\.studio\.connector\.plugin\.v1~[^"]+)"/g)) instances.add(m[1]);
    if (!/ProviderDriver for /.test(text)) continue;
    for (const m of text.matchAll(/fn provider\(&self\) -> &'static str \{\s*([^}]+?)\s*\}/g)) {
      const body = m[1];
      if (/^self\.[a-z_]+$/.test(body)) {
        const listed = /const CONFIGURED_PROVIDERS: &\[&str\] = &\[([^\]]*)\];/.exec(text)?.[1] ?? '';
        for (const item of listed.split(',').map((x) => x.trim()).filter(Boolean)) {
          const id = idOf(item);
          if (id) providers.add(id);
        }
        continue;
      }
      const id = idOf(body);
      if (id) providers.add(id);
    }
  }
  return { providers, instances };
}

/** The core's gears and domains: `api_contract::DOMAINS` and its declared gears. */
function coreGears() {
  const out = new Set();
  const contract = fs.readFileSync(path.join(BACKEND, 'src', 'api_contract.rs'), 'utf8');
  const block = /const DOMAINS: &\[&str\] = &\[([\s\S]*?)\];/.exec(contract)?.[1] ?? '';
  for (const m of block.matchAll(/"([^"]+)"/g)) out.add(m[1]);
  for (const f of walk(path.join(BACKEND, 'src')).filter((p) => /[\\/](mod|gear)\.rs$/.test(p))) {
    const text = withoutComments(fs.readFileSync(f, 'utf8'));
    for (const m of text.matchAll(/#\[toolkit::gear\([^\]]*?name = "([^"]+)"/g)) out.add(m[1]);
  }
  return out;
}

// ── Running things ────────────────────────────────────────────────────────

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { encoding: 'utf8', env, ...opts });
  return { ok: r.status === 0, out: `${r.stdout ?? ''}${r.stderr ?? ''}`, status: r.status };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function http(method, url, body) {
  try {
    const res = await fetch(`${BASE}${url}`, {
      method,
      headers: {
        authorization: `Bearer ${TOKEN}`,
        accept: 'application/json, text/event-stream',
        ...(body ? { 'content-type': 'application/json' } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
      signal: AbortSignal.timeout(30_000),
    });
    return { status: res.status, text: await res.text() };
  } catch (e) {
    return { status: 0, text: String(e) };
  }
}

function startPostgres() {
  section(`PostgreSQL (${PG_IMAGE}) on 127.0.0.1:5433`);
  run('docker', ['rm', '-f', PG_NAME]);
  let image = PG_IMAGE;
  if (!run('docker', ['pull', '--quiet', image]).ok) {
    console.log(`  could not pull ${image}; building studio-backend/docker/graph-postgres`);
    image = 'core-boot-proof-graph-postgres:local';
    const built = run('docker', ['build', '-q', '-t', image, path.join(BACKEND, 'docker', 'graph-postgres')]);
    if (!built.ok) {
      console.log(built.out);
      return false;
    }
  }
  const started = run('docker', [
    'run', '-d', '--name', PG_NAME,
    '-e', 'POSTGRES_USER=studio', '-e', `POSTGRES_PASSWORD=${env.STUDIO_PG_PASSWORD}`, '-e', 'POSTGRES_DB=studio',
    '-p', '127.0.0.1:5433:5432', image,
  ]);
  if (!started.ok) {
    console.log(started.out);
    return false;
  }
  return true;
}

/** Whether something listens on 127.0.0.1:`port`, tried for two minutes. */
async function portOpen(port) {
  const net = await import('node:net');
  for (let i = 0; i < 60; i++) {
    const open = await new Promise((resolve) => {
      const socket = net.connect({ host: '127.0.0.1', port }, () => {
        socket.end();
        resolve(true);
      });
      socket.on('error', () => resolve(false));
    });
    if (open) return true;
    await sleep(2000);
  }
  return false;
}

async function postgresReady() {
  for (let i = 0; i < 60; i++) {
    if (run('docker', ['exec', PG_NAME, 'pg_isready', '-U', 'studio', '-d', 'studio']).ok) return true;
    await sleep(2000);
  }
  console.log(run('docker', ['logs', '--tail', '50', PG_NAME]).out);
  return false;
}

// ── The proof ─────────────────────────────────────────────────────────────

async function main() {
  if (!fs.existsSync(BIN)) {
    console.log(`no backend binary at ${BIN}: build it first (cargo build --features theia-bridge)`);
    process.exit(2);
  }
  const kits = kitVocabulary();
  const core = coreGears();
  const kitGears = new Map();
  for (const k of kits) for (const g of k.gears) if (!core.has(g)) kitGears.set(g, k.slug);
  console.log(`${kits.length} kits, ${kitGears.size} kit gears, read from kits/*/kit.json and the kit crates`);

  if (PG_EXTERNAL ? !(await portOpen(5433)) : !startPostgres() || !(await postgresReady())) {
    fail('setup', 'PostgreSQL did not start');
    return;
  }

  section('Bootstrap: the gear databases (config/postgres.yaml)');
  // A server that has just opened its port may still be starting up.
  let boot = run(BIN, ['--config', 'config/postgres.yaml', 'bootstrap', '--apply'], { cwd: BACKEND });
  for (let i = 0; i < 20 && !boot.ok && /starting up|not yet accepting/.test(boot.out); i++) {
    await sleep(3000);
    boot = run(BIN, ['--config', 'config/postgres.yaml', 'bootstrap', '--apply'], { cwd: BACKEND });
  }
  if (!boot.ok) {
    console.log(boot.out.split('\n').slice(-40).join('\n'));
    fail('setup', `bootstrap --apply exited ${boot.status}`);
    return;
  }
  pass('bootstrap --apply');

  section('Boot: STUDIO_EDITION=studio STUDIO_KITS_ENABLED=none');
  fs.mkdirSync(path.dirname(LOG), { recursive: true });
  const logFd = fs.openSync(LOG, 'w');
  const server = spawn(BIN, ['--config', 'config/postgres.yaml', 'run'], {
    cwd: BACKEND,
    env: { ...env, NO_COLOR: '1' },
    stdio: ['ignore', logFd, logFd],
  });
  let exited = null;
  server.on('exit', (code) => {
    exited = code;
  });
  let healthy = false;
  for (let i = 0; i < BOOT_SECS / 2 && exited === null; i++) {
    const h = await http('GET', '/health');
    if (h.status === 200) {
      healthy = true;
      break;
    }
    await sleep(2000);
  }
  try {
    if (!healthy) {
      fail('boot', exited === null ? `/cf/health did not answer 200 within ${BOOT_SECS}s` : `the backend exited ${exited} while booting`);
    } else {
      pass('/cf/health answers 200');
      await checks(kits, kitGears);
    }
  } finally {
    server.kill('SIGTERM');
    await sleep(2000);
    if (exited === null) server.kill('SIGKILL');
    fs.closeSync(logFd);
  }
  checkLog(kitGears);
}

async function checks(kits, kitGears) {
  section('1. No kit gear starts: no kit REST domain answers');
  for (const k of kits) {
    for (const read of k.reads.slice(0, 1)) {
      const domain = read.split('/')[1];
      if (!kitGears.has(domain)) continue;
      const r = await http('GET', read);
      if (r.status === 404) pass(`${k.slug}: GET ${read} is not served (404)`);
      else fail('kit gears off', `${k.slug}: GET ${read} answered ${r.status}, a switched-off kit serves nothing`);
    }
  }

  section('2. MCP tools/list holds only core tools');
  const r = await http('POST', '/studio-mcp/v1/messages', { jsonrpc: '2.0', id: 1, method: 'tools/list' });
  let tools = null;
  try {
    const text = r.text.trim().startsWith('{') ? r.text : (/^data: (.*)$/m.exec(r.text)?.[1] ?? '');
    tools = JSON.parse(text).result.tools.map((t) => t.name);
  } catch {
    fail('mcp', `tools/list answered ${r.status}: ${r.text.slice(0, 300)}`);
  }
  if (tools) {
    const order = fs.readFileSync(path.join(BACKEND, 'src', 'mcp', 'tools_order.txt'), 'utf8');
    const gearOf = new Map();
    for (const line of order.split('\n')) {
      const [gear, tool] = line.split('#')[0].trim().split(/\s+/);
      if (gear && tool) gearOf.set(tool, gear);
    }
    const kitTools = new Map();
    for (const k of kits) for (const t of k.tools) kitTools.set(t, k.slug);
    const leaked = tools.filter((t) => kitTools.has(t) || kitGears.has(gearOf.get(t)));
    console.log(`  ${tools.length} tools listed`);
    if (leaked.length === 0) pass('no kit tool is listed');
    for (const t of leaked) fail('mcp', `kit tool listed: ${t} (${kitTools.get(t) ?? kitGears.get(gearOf.get(t))})`);
  }

  section('3. The core routes answer');
  const routes = [
    ['organizations', '/studio-organizations/v1/capabilities'],
    ['projects', '/studio-organizations/v1/project-types'],
    ['connectors', '/studio-connector/v1/providers'],
    ['kit catalogue', '/studio-kits/v1/catalog'],
    ['edition', '/studio-kits/v1/edition'],
    ['events', '/studio-events/v1/catalog'],
    ['sessions', '/studio-session/v1/sessions'],
    ['the person', '/studio-user/v1/me'],
  ];
  for (const [what, route] of routes) {
    const res = await http('GET', route);
    // Answered: the route is served and did not fail inside. A 4xx other than
    // 404 is an answer (a query it wants, a right the token lacks).
    if (res.status >= 200 && res.status < 500 && res.status !== 404) pass(`${what}: GET ${route} ${res.status}`);
    else fail('core routes', `${what}: GET ${route} answered ${res.status} ${res.text.slice(0, 200)}`);
  }

  await kitsLeaveNoTrace(kits);
}

const parsed = (res) => {
  try {
    return JSON.parse(res.text);
  } catch {
    return null;
  }
};

/** Check 5: a new organization's model and the provider list carry no kit. */
async function kitsLeaveNoTrace(kits) {
  section("5. A new organization has none of a kit's model; no kit's provider is listed");
  const kitTypes = new Map();
  const kitProviderIds = new Map();
  const kitInstances = new Map();
  for (const k of kits) {
    for (const t of k.types) kitTypes.set(t, k.slug);
    for (const p of k.providers) kitProviderIds.set(p, k.slug);
    for (const i of k.instances) kitInstances.set(i, k.slug);
  }
  console.log(`  ${kitTypes.size} kit types, ${kitProviderIds.size} kit providers, read from the kits`);

  const made = await http('POST', '/studio-organizations/v1/organizations', { name: 'core-boot-proof' });
  const org = made.status === 201 ? parsed(made)?.id : null;
  if (org) pass(`an organization is made after boot (${org})`);
  else console.log(`  note the token cannot make an organization here (${made.status}): the platform's model is read instead`);
  const query = org ? `?organization_id=${encodeURIComponent(org)}` : '';
  const model = await http('GET', `/studio-domain-model/v1/types${query}`);
  const doc = parsed(model)?.ontology;
  if (model.status !== 200 || !doc) {
    fail('kit model', `GET /studio-domain-model/v1/types${query} answered ${model.status} ${model.text.slice(0, 200)}`);
  } else {
    const where = org ? 'the new organization' : 'the platform';
    const found = [];
    // The model's types by name, whichever form the document keeps them in.
    const raw = doc.entities && typeof doc.entities === 'object' ? doc.entities : {};
    const entities = new Map(
      Array.isArray(raw) ? raw.map((e) => [e?.name ?? e?.id, e]) : Object.entries(raw),
    );
    const norm = (t) => String(t ?? '').replace(/-/g, '_');
    const kitOf = (t) => kitTypes.get(t) ?? [...kitTypes].find(([k]) => norm(k) === norm(t))?.[1];
    const visit = (node, at) => {
      if (Array.isArray(node)) return node.forEach((n, i) => visit(n, `${at}[${i}]`));
      if (!node || typeof node !== 'object') return;
      const name = node.name ?? node.id ?? '';
      if (node.origin === 'kit' || node.meta?.origin === 'kit')
        found.push(`${at} ${name}: origin kit (${node.kit ?? node.meta?.kit ?? '?'})`);
      if (node.relationType === 'shows') {
        const target = entities.get(node.relation);
        // A tab onto a type a kit declares, where no gear of the core holds it.
        if (kitOf(node.relation) && (!target || target.meta?.origin === 'kit'))
          found.push(`${at} ${name}: a \`shows\` tab onto ${node.relation} (kit ${kitOf(node.relation)})`);
      }
      for (const [k, v] of Object.entries(node)) if (v && typeof v === 'object') visit(v, `${at}.${k}`);
    };
    visit(doc, 'ontology');
    if (found.length === 0) pass(`${where}'s model has no field of origin kit and no kit's tab (${entities.size} types)`);
    for (const f of found.slice(0, 30)) fail('kit model', `${where}: ${f}`);
  }

  const listed = await http('GET', '/studio-connector/v1/providers');
  const items = parsed(listed)?.items;
  if (listed.status !== 200 || !Array.isArray(items)) {
    fail('kit providers', `GET /studio-connector/v1/providers answered ${listed.status} ${listed.text.slice(0, 200)}`);
    return;
  }
  const leaked = items.filter((p) => kitProviderIds.has(p.provider) || kitInstances.has(p.instance_id));
  console.log(`  ${items.length} providers listed: ${items.map((p) => p.provider).join(', ')}`);
  if (leaked.length === 0) pass("no kit's connector provider is listed");
  for (const p of leaked)
    fail('kit providers', `kit provider listed: ${p.provider} (${kitProviderIds.get(p.provider) ?? kitInstances.get(p.instance_id)})`);
}

const reEscape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

function checkLog(kitGears) {
  // Without its colours: a log written to a file may still carry them.
  const log = (fs.existsSync(LOG) ? fs.readFileSync(LOG, 'utf8') : '').replace(/\x1b\[[0-9;]*m/g, '');
  section('1. No kit gear starts: each says so in the log');
  for (const [gear, kit] of kitGears) {
    const said = log
      .split('\n')
      .some((l) => l.includes('does not start') && new RegExp(`gear[=:"\\s]+"?${reEscape(gear)}(?![\\w-])`).test(l));
    if (said) pass(`${gear} (${kit}) does not start`);
    else fail('kit gears off', `${gear} (${kit}): the log does not say it does not start`);
  }
  section('4. The log has no error');
  // The proof's own polling of /cf/health while the backend boots answers
  // 503 and is logged as an error; it is not the backend's.
  const errors = log.split('\n').filter((l) => /\bERROR\b/.test(l) && !/uri=\/health\b/.test(l));
  if (errors.length === 0) pass('no ERROR line');
  else {
    fail('log', `${errors.length} ERROR line(s)`);
    for (const l of errors.slice(0, 30)) console.log(`       ${l.slice(0, 400)}`);
  }
  console.log(`\nThe backend's log: ${path.relative(ROOT, LOG)}`);
}

try {
  await main();
} catch (e) {
  fail('proof', String(e?.stack ?? e));
} finally {
  if (!PG_EXTERNAL) run('docker', ['rm', '-f', PG_NAME]);
}
section('Summary');
if (failures.length === 0) {
  console.log('The core boots with every kit off.');
  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, '### Core boot proof (kits off): passed\n');
  }
} else {
  console.log(`${failures.length} check(s) failed:`);
  for (const f of failures) console.log(`  - ${f}`);
  if (process.env.GITHUB_STEP_SUMMARY) {
    fs.appendFileSync(
      process.env.GITHUB_STEP_SUMMARY,
      `### Core boot proof (kits off): ${failures.length} failed\n\n${failures.map((f) => `- ${f}`).join('\n')}\n`,
    );
  }
  process.exitCode = 1;
}
