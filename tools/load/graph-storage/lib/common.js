// Shared plumbing for the graph-storage load scenarios.
//
// Everything a run needs comes from environment variables (see README.md):
// no hostname, id or credential is ever written in this directory, because
// the repository is public.
import http from 'k6/http';
import exec from 'k6/execution';
import { check, sleep } from 'k6';

// ---------------------------------------------------------------- settings

const env = __ENV;

function required(name) {
  const v = env[name];
  if (v === undefined || v === '') {
    throw new Error(`${name} is not set (see tools/load/graph-storage/README.md)`);
  }
  return v;
}

function num(name, dflt) {
  const v = env[name];
  if (v === undefined || v === '') return dflt;
  const n = Number(v);
  if (!Number.isFinite(n)) throw new Error(`${name}=${v} is not a number`);
  return n;
}

function readToken() {
  // TOKEN_FILE is read once, in the init context, and never logged. The
  // runner mounts the file read-only and passes only its in-container path.
  if (env.TOKEN_FILE) return open(env.TOKEN_FILE).trim();
  if (env.TOKEN) return env.TOKEN.trim();
  throw new Error('neither TOKEN_FILE nor TOKEN is set');
}

export const cfg = {
  baseUrl: required('BASE_URL').replace(/\/+$/, ''),
  token: readToken(),
  org: env.ORG_ID || '',
  workspace: env.WORKSPACE_ID || '',
  project: env.PROJECT_ID || '',
  // Comma-separated extra projects for the browse mix (all must be readable).
  projects: (env.PROJECT_IDS || env.PROJECT_ID || '').split(',').map((s) => s.trim()).filter(Boolean),
  runId: env.RUN_ID || `${Date.now().toString(36)}`,
  // Steps of the ramp: VUs in `vus` mode, iterations/s in `arrival` mode.
  steps: null, // from STEPS, else the scenario's default (see defaultSteps)
  // RATE caps the ramp: steps above it are dropped. Start small on a shared stand.
  rate: num('RATE', 0),
  hold: env.DURATION || '2m', // how long each step is held
  ramp: env.RAMP || '20s', // how long the move to the next step takes
  p95Ms: num('P95_MS', 3000),
  maxErrorRate: num('MAX_ERROR_RATE', 0.05),
  thinkMs: num('THINK_MS', 1000),
  allowWrites: env.ALLOW_WRITES === '1',
  summaryDir: (env.SUMMARY_DIR || '/results').replace(/\/+$/, ''),
  timeout: env.HTTP_TIMEOUT || '30s',
};

export const PREFIX = 'loadtest-';

// Requests made by the preflight are tagged phase:probe, all others
// phase:load. Only phase:load counts towards the abort thresholds, so a
// route the stand cannot serve is dropped by its probe instead of stopping
// the run.
let phase = 'load';
export function currentPhase() {
  return phase;
}

let scenarioSteps = '1,5,10,25,50';
/** A scenario's own ramp, used when STEPS is not set. Call before options(). */
export function defaultSteps(list) {
  scenarioSteps = list;
}

export function effectiveSteps() {
  let s = (env.STEPS || scenarioSteps)
    .split(',')
    .map((x) => Number(x.trim()))
    .filter((n) => n > 0);
  if (cfg.rate > 0) s = s.filter((n) => n <= cfg.rate);
  if (s.length === 0) s = [cfg.rate > 0 ? cfg.rate : 1];
  return s;
}

// ------------------------------------------------------------------- stages

function seconds(d) {
  const m = /^(\d+(?:\.\d+)?)(ms|s|m|h)$/.exec(d);
  if (!m) throw new Error(`cannot read the duration ${d}`);
  const n = Number(m[1]);
  return { ms: n / 1000, s: n, m: n * 60, h: n * 3600 }[m[2]];
}

function stagesFor(steps) {
  const out = [];
  for (const target of steps) {
    out.push({ target, duration: cfg.ramp });
    out.push({ target, duration: cfg.hold });
  }
  out.push({ target: 0, duration: cfg.ramp });
  return out;
}

// The step a request is made in, from the time the test has run: each
// request is tagged `step:<n>` so the summary holds p95 and errors per step,
// which is where the knee shows.
let plan = null;
function buildPlan() {
  const marks = [];
  let at = 0;
  for (const target of effectiveSteps()) {
    at += seconds(cfg.ramp) + seconds(cfg.hold);
    marks.push({ until: at, step: target });
  }
  return marks;
}

export function tagStep() {
  let label = 'ramp-down';
  try {
    if (!plan) plan = buildPlan();
    const t = exec.instance.currentTestRunDuration / 1000;
    for (const m of plan) {
      if (t < m.until) {
        label = String(m.step);
        break;
      }
    }
    exec.vu.metrics.tags.step = label;
  } catch (_) {
    // --iterations runs (the dry run) have no plan to place a request in.
  }
  return label;
}

/**
 * Options for a scenario: a ramp in steps, the abort thresholds, and one
 * informational threshold per route and per step so the summary carries them.
 * mode: 'vus' (closed model, sessions) or 'arrival' (open model, iterations/s).
 */
export function options({ mode = 'vus', routes = [], maxVUs } = {}) {
  const steps = effectiveSteps();
  const top = Math.max(...steps);
  const scenario =
    mode === 'arrival'
      ? {
          executor: 'ramping-arrival-rate',
          startRate: 0,
          timeUnit: '1s',
          preAllocatedVUs: Math.max(2, top),
          maxVUs: maxVUs || Math.max(4, top * 4),
          stages: stagesFor(steps),
          exec: 'default',
        }
      : {
          executor: 'ramping-vus',
          startVUs: 0,
          stages: stagesFor(steps),
          gracefulRampDown: '30s',
          exec: 'default',
        };
  const thresholds = {
    // The abort conditions: a shared stand is not ours to push over.
    'http_req_failed{phase:load}': [{ threshold: `rate<${cfg.maxErrorRate}`, abortOnFail: true, delayAbortEval: '20s' }],
    'http_req_duration{phase:load}': [{ threshold: `p(95)<${cfg.p95Ms}`, abortOnFail: true, delayAbortEval: '20s' }],
  };
  for (const r of routes) {
    thresholds[`http_req_duration{route:${r},phase:load}`] = [`p(95)<${cfg.p95Ms}`];
    thresholds[`http_req_failed{route:${r},phase:load}`] = [`rate<${cfg.maxErrorRate}`];
    thresholds[`http_reqs{route:${r},phase:load}`] = ['count>=0'];
  }
  for (const s of steps) {
    thresholds[`http_req_duration{step:${s},phase:load}`] = [`p(95)<${cfg.p95Ms}`];
    thresholds[`http_req_failed{step:${s},phase:load}`] = [`rate<${cfg.maxErrorRate}`];
    thresholds[`http_reqs{step:${s},phase:load}`] = ['count>=0'];
  }
  return {
    scenarios: { main: scenario },
    thresholds,
    setupTimeout: '120s',
    teardownTimeout: '300s',
    summaryTrendStats: ['avg', 'med', 'p(90)', 'p(95)', 'p(99)', 'max'],
    noConnectionReuse: false,
    userAgent: 'studio-load-kit/1 (k6)',
    tags: { run_id: cfg.runId },
  };
}

// --------------------------------------------------------------------- http

function qs(query) {
  if (!query) return '';
  const parts = [];
  for (const [k, v] of Object.entries(query)) {
    if (v === undefined || v === null || v === '') continue;
    parts.push(`${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`);
  }
  return parts.length ? `?${parts.join('&')}` : '';
}

/**
 * One call to Studio, tagged by route. `expect` lists the statuses that are
 * a success for this call; anything else counts towards http_req_failed.
 */
export function call(method, path, { route, query, body, expect = [200], headers = {}, timeout } = {}) {
  const url = `${cfg.baseUrl}${path}${qs(query)}`;
  const params = {
    headers: Object.assign(
      {
        Authorization: `Bearer ${cfg.token}`,
        Accept: 'application/json',
      },
      body !== undefined ? { 'Content-Type': 'application/json' } : {},
      headers,
    ),
    tags: { route, name: route, phase },
    timeout: timeout || cfg.timeout,
    responseCallback: http.expectedStatuses(...expect),
  };
  const payload = body === undefined ? null : typeof body === 'string' ? body : JSON.stringify(body);
  const res = http.request(method, url, payload, params);
  check(res, { [`${route} ${expect.join('|')}`]: (r) => expect.includes(r.status) }, { route, phase });
  if (res.status === 401) {
    // A token that expired mid-run turns every later call into noise.
    exec.test.abort(`401 on ${route}: the token is missing, wrong or expired`);
  }
  return res;
}

export function json(res) {
  try {
    return res.json();
  } catch (_) {
    return null;
  }
}

/** Items of a list response, whatever the envelope is called. */
export function items(res) {
  const b = json(res);
  if (!b) return [];
  if (Array.isArray(b)) return b;
  for (const k of ['items', 'data', 'nodes', 'objects', 'results', 'documents', 'edges', 'entries']) {
    if (Array.isArray(b[k])) return b[k];
  }
  return [];
}

export function pick(list) {
  return list.length ? list[Math.floor(Math.random() * list.length)] : undefined;
}

export function think(scale = 1) {
  const ms = cfg.thinkMs * scale * (0.5 + Math.random());
  if (ms > 0) sleep(ms / 1000);
}

// ---------------------------------------------------------------- preflight

/**
 * Before any load: is the stand there, and does the token work? Then probe
 * each route once so a route the stand cannot serve (a kit not installed, a
 * project not set up for it) is left out of the mix instead of failing every
 * call. Returns the routes that answered as expected.
 */
export function preflight(probes) {
  const prefix = (env.API_PREFIX === undefined ? '/cf' : env.API_PREFIX).replace(/\/+$/, '');
  const ping = http.get(`${cfg.baseUrl}${prefix}/studio-organizations/v1/capabilities`, {
    headers: { Authorization: `Bearer ${cfg.token}`, Accept: 'application/json' },
    tags: { route: 'preflight', name: 'preflight', phase: 'probe' },
    timeout: '10s',
    responseCallback: http.expectedStatuses(200),
  });
  if (ping.status === 0) {
    exec.test.abort(`BASE_URL does not answer (${ping.error || 'no response'}); nothing was sent`);
  }
  if (ping.status === 401 || ping.status === 403) {
    exec.test.abort(`the token is refused (${ping.status}); nothing else was sent`);
  }
  const enabled = {};
  phase = 'probe';
  try {
    for (const [route, fn] of Object.entries(probes)) {
      let res;
      try {
        res = fn();
      } catch (e) {
        console.warn(`probe ${route}: skipped (${e.message})`);
        continue;
      }
      if (res && res.status >= 200 && res.status < 300) {
        enabled[route] = true;
      } else {
        console.warn(`probe ${route}: ${res ? res.status : 'no response'} ${why(res)}, left out of the mix`);
      }
    }
  } finally {
    phase = 'load';
  }
  if (Object.keys(enabled).length === 0) {
    exec.test.abort('no route of this scenario answered its probe; check the ids in the environment');
  }
  console.log(`routes in the mix: ${Object.keys(enabled).join(', ')}`);
  return enabled;
}

// What a refusal says, short: the error's reason or code, or the start of the body.
function why(res) {
  if (!res || !res.body) return '';
  try {
    const b = JSON.parse(res.body);
    const reason = b.reason || b.code || (b.error && (b.error.reason || b.error.code || b.error.message)) || b.title || b.detail;
    if (reason) return `(${String(reason).slice(0, 160)})`;
  } catch (_) {
    // not JSON
  }
  return `(${String(res.body).slice(0, 160).replace(/\s+/g, ' ')})`;
}

export function needIds(...names) {
  const missing = names.filter((n) => !env[n]);
  if (missing.length) throw new Error(`set ${missing.join(', ')} for this scenario`);
}

/** Weighted choice over the routes that passed their probe. */
export function weighted(mix, enabled) {
  const live = mix.filter(([route]) => enabled[route]);
  const total = live.reduce((a, [, w]) => a + w, 0);
  let r = Math.random() * total;
  for (const entry of live) {
    r -= entry[1];
    if (r <= 0) return entry;
  }
  return live[live.length - 1];
}

// ------------------------------------------------------------------ summary

function fmt(v) {
  return v === undefined ? '-' : v >= 100 ? v.toFixed(0) : v.toFixed(1);
}

/** JSON summary to SUMMARY_DIR, a short per-route and per-step table to stdout. */
export function summary(name) {
  return function handleSummary(data) {
    const rows = [];
    const per = (kind) => {
      const out = [];
      for (const [key, m] of Object.entries(data.metrics)) {
        const mm = new RegExp(`^http_req_duration\\{${kind}:([^,}]+),phase:load\\}$`).exec(key);
        if (!mm) continue;
        const failed = data.metrics[`http_req_failed{${kind}:${mm[1]},phase:load}`];
        const reqs = data.metrics[`http_reqs{${kind}:${mm[1]},phase:load}`];
        const n = reqs ? reqs.values.count : undefined;
        // Per step, the rate is over the step's hold and ramp; per route, over the run.
        const secs = kind === 'step' ? seconds(cfg.ramp) + seconds(cfg.hold) : data.state.testRunDurationMs / 1000;
        const v = m.values || {};
        out.push({
          key: kind === 'step' ? Number(mm[1]) || 1e9 : mm[1],
          line: `  ${mm[1].padEnd(34)} n=${String(n ?? '-').padStart(6)}  rps=${n ? (n / secs).toFixed(1).padStart(6) : '     -'}  p50=${fmt(v.med).padStart(6)}  p95=${fmt(
            v['p(95)'],
          ).padStart(6)}  p99=${fmt(v['p(99)']).padStart(6)}  max=${fmt(v.max).padStart(6)}  err=${
            failed ? (failed.values.rate * 100).toFixed(1) : '-'
          }%`,
        });
      }
      return out.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0)).map((o) => o.line);
    };
    rows.push(`== ${name} (run ${cfg.runId}) ==`);
    rows.push('per route (ms):');
    rows.push(...per('route'));
    rows.push('per step (ms):');
    rows.push(...per('step'));
    const crossed = Object.entries(data.metrics)
      .filter(([, m]) => m.thresholds && Object.values(m.thresholds).some((t) => !t.ok))
      .map(([k]) => k);
    // The abort thresholds are the ones on phase:load alone; the rest are per route or step.
    const isAbort = (k) => /^[a-z_]+\{phase:load\}$/.test(k);
    const abort = crossed.filter(isAbort);
    const info = crossed.filter((k) => !isAbort(k));
    rows.push(abort.length ? `ABORT thresholds crossed: ${abort.join(', ')}` : 'no abort threshold crossed');
    if (info.length) rows.push(`over the line (informational, per route/step): ${info.join(', ')}`);
    const file = `${cfg.summaryDir}/${name}-${cfg.runId}.json`;
    return {
      stdout: `${rows.join('\n')}\n`,
      [file]: JSON.stringify({ scenario: name, run_id: cfg.runId, steps: effectiveSteps(), ...data }, null, 2),
    };
  };
}
