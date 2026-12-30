#!/usr/bin/env node
// Which frontend projects a change needs (scripts/lib/frontend-scope.mjs),
// for CI's test-frontend on a branch.
//
//   node scripts/frontend-test-scope.mjs --base origin/main   # git diff <merge-base>..HEAD
//   node scripts/frontend-test-scope.mjs --all                # everything (main, dispatch, tags)
//   git diff --name-only ... | node scripts/frontend-test-scope.mjs --files -
//
// Prints the scope. Under GitHub Actions it also writes the step outputs
//   full=true|false
//   vitest_args=--project root --project shell --project <package>...
//               (all: --project=!shell-build-output; that one runs after the build)
//   type_check_only=<package>,...                                         (empty when full)
//   type_check_skip=true when the scope has no package to type-check
// and a table to the job summary.

import { execFileSync } from 'node:child_process';
import { appendFileSync, readFileSync } from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';
import { BUILD_OUTPUT_PROJECT, listFrontendPackages, selectScope } from './lib/frontend-scope.mjs';

const frontendRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(frontendRoot, '..');

function usage(code) {
  console.log('Usage: node scripts/frontend-test-scope.mjs (--base <ref> | --files <file|-> | --all)');
  process.exit(code);
}

function parseArgs(argv) {
  /** @type {{ base?: string, files?: string, all: boolean }} */
  const out = { all: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--all') out.all = true;
    else if (arg === '--base' || arg === '--files') {
      const value = argv[++i];
      if (value === undefined) usage(1);
      out[arg.slice(2)] = value;
    } else if (arg.startsWith('--base=')) out.base = arg.slice('--base='.length);
    else if (arg.startsWith('--files=')) out.files = arg.slice('--files='.length);
    else if (arg === '-h' || arg === '--help') usage(0);
    else {
      console.error(`Unknown argument: ${arg}`);
      usage(1);
    }
  }
  if (Number(out.all) + Number(out.base !== undefined) + Number(out.files !== undefined) !== 1) usage(1);
  return out;
}

/** The files changed since the merge base of `base` and HEAD, both sides of a rename. */
function changedSince(base) {
  const git = (/** @type {string[]} */ args) =>
    execFileSync('git', args, { cwd: repoRoot, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }).trim();
  const mergeBase = git(['merge-base', base, 'HEAD']);
  return git(['diff', '--name-only', '--no-renames', mergeBase, 'HEAD']).split('\n').filter(Boolean);
}

const args = parseArgs(process.argv.slice(2));
const packages = listFrontendPackages(frontendRoot);

let scope;
if (args.all) {
  scope = { ...selectScope(['studio-frontend/package.json'], packages, repoRoot), reason: 'a full run (main, a tag, a dispatch)' };
} else {
  let files;
  try {
    files = args.base !== undefined
      ? changedSince(args.base)
      : readFileSync(args.files === '-' ? 0 : /** @type {string} */ (args.files), 'utf8').split('\n');
  } catch (error) {
    // No merge base (a shallow or unrelated history): test everything.
    console.warn(`Cannot list the changed files (${error instanceof Error ? error.message : error}); running everything.`);
    files = ['studio-frontend/package.json'];
  }
  scope = selectScope(files, packages, repoRoot);
}

const testedPackages = scope.projects.filter((name) => name !== 'root' && name !== 'shell');
console.log(`Scope: ${scope.full ? 'everything' : 'selected'} (${scope.reason})`);
if (!scope.full) {
  console.log(`Changed packages: ${scope.changed.join(', ') || 'none'}`);
  console.log(`Vitest projects: ${scope.projects.join(', ')}`);
  console.log(`Type-check: ${scope.typeCheck.join(', ') || 'none'}`);
}

if (process.env.GITHUB_OUTPUT) {
  const lines = [
    `full=${scope.full}`,
    `vitest_args=${scope.full ? `--project=!${BUILD_OUTPUT_PROJECT}` : scope.projects.map((name) => `--project ${name}`).join(' ')}`,
    `type_check_only=${scope.full ? '' : scope.typeCheck.join(',')}`,
    `type_check_skip=${!scope.full && scope.typeCheck.length === 0}`,
  ];
  appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join('\n')}\n`);
}

if (process.env.GITHUB_STEP_SUMMARY) {
  const list = (/** @type {string[]} */ names) => (names.length ? names.map((n) => `\`${n}\``).join(', ') : 'none');
  const summary = scope.full
    ? `### Frontend test scope: everything\n\nWhy: ${scope.reason}. Every Vitest project runs, and the type-check of all ${scope.typeCheck.length} packages.\n`
    : [
        '### Frontend test scope: selected',
        '',
        `Why: ${scope.reason}. \`root\` and \`shell\` always run.`,
        '',
        '| | |',
        '|---|---|',
        `| Changed packages | ${list(scope.changed)} |`,
        `| Vitest projects | \`root\`, \`shell\`${testedPackages.length ? `, ${list(testedPackages)}` : ''} |`,
        `| Type-check | ${list(scope.typeCheck)} |`,
        '',
      ].join('\n');
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${summary}\n`);
}
