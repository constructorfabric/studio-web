// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { GitSpaceRequestDto } from '@constructor-studio/mfe-shared';
import type { RunnerSettings } from '../api/GiteaApiService';
import {
  bodyOf,
  changed,
  formOf,
  httpsAddress,
  pemCertificate,
  pinned,
  problemsOf,
  runnerRows,
  runnerState,
  sourceKey,
} from './runners';

const DIGEST = 'a'.repeat(64);
const CA = '-----BEGIN CERTIFICATE-----\nMIIBszCCAVmgAwIBAgIUexample\n-----END CERTIFICATE-----';

const stored = (over: Partial<RunnerSettings> = {}): RunnerSettings => ({
  source: 'stored',
  cluster_url: 'https://cluster.example.com:6443',
  cluster_ca: CA,
  runner_image: `registry.example.com/runner@sha256:${DIGEST}`,
  job_image: `registry.example.com/job@sha256:${DIGEST}`,
  token_set: true,
  environment: false,
  updated_at: '2026-12-22T10:00:00Z',
  updated_by: 'u1',
  ...over,
});

const request = (id: string, name: string, status: GitSpaceRequestDto['status'], giteaOrg?: string): GitSpaceRequestDto => ({
  organization_id: id,
  organization_name: name,
  status,
  requested_by: 'u1',
  requested_at: '2026-12-15T10:00:00Z',
  progress: { member_added: true, ...(giteaOrg ? { gitea_org: giteaOrg } : {}) },
  updated_at: '2026-12-15T10:00:00Z',
});

describe('the form', () => {
  it('starts from what is stored, the token always empty', () => {
    expect(formOf(stored())).toEqual({
      cluster_url: 'https://cluster.example.com:6443',
      cluster_ca: CA,
      cluster_token: '',
      runner_image: `registry.example.com/runner@sha256:${DIGEST}`,
      job_image: `registry.example.com/job@sha256:${DIGEST}`,
    });
    expect(formOf(stored({ source: 'none', cluster_url: null, cluster_ca: null, runner_image: null, job_image: null }))).toEqual({
      cluster_url: '',
      cluster_ca: '',
      cluster_token: '',
      runner_image: '',
      job_image: '',
    });
    expect(formOf(null).cluster_url).toBe('');
  });

  it('sends the fields trimmed, and the token only when one is typed', () => {
    const form = { ...formOf(stored()), cluster_url: '  https://cluster.example.com:6443 ' };
    expect(bodyOf(form)).toEqual({
      cluster_url: 'https://cluster.example.com:6443',
      cluster_ca: CA,
      runner_image: `registry.example.com/runner@sha256:${DIGEST}`,
      job_image: `registry.example.com/job@sha256:${DIGEST}`,
    });
    expect('cluster_token' in bodyOf({ ...form, cluster_token: '   ' })).toBe(false);
    expect(bodyOf({ ...form, cluster_token: ' eyJtoken ' }).cluster_token).toBe('eyJtoken');
  });

  it('says what is changed against what is stored', () => {
    expect(changed(formOf(stored()), stored())).toBe(false);
    expect(changed({ ...formOf(stored()), cluster_token: 'eyJtoken' }, stored())).toBe(true);
    expect(changed({ ...formOf(stored()), job_image: 'other' }, stored())).toBe(true);
    expect(changed(formOf(null), null)).toBe(false);
  });
});

describe('the checks', () => {
  it('take an https address with a host, and nothing else', () => {
    expect(httpsAddress('https://cluster.example.com:6443')).toBe(true);
    expect(httpsAddress('https://10.0.0.1:6443/')).toBe(true);
    expect(httpsAddress('http://cluster.example.com')).toBe(false);
    expect(httpsAddress('https://')).toBe(false);
    expect(httpsAddress('https://user@cluster.example.com')).toBe(false);
    expect(httpsAddress('cluster.example.com')).toBe(false);
  });

  it('take a PEM bundle with a whole certificate', () => {
    expect(pemCertificate(CA)).toBe(true);
    expect(pemCertificate(`${CA}\n${CA}`)).toBe(true);
    expect(pemCertificate('-----BEGIN CERTIFICATE-----\nMIIB')).toBe(false);
    expect(pemCertificate('-----END CERTIFICATE----- -----BEGIN CERTIFICATE-----')).toBe(false);
    expect(pemCertificate('not a certificate')).toBe(false);
  });

  it('take an image pinned by its digest', () => {
    expect(pinned(`registry.example.com/runner@sha256:${DIGEST}`)).toBe(true);
    expect(pinned(`registry.example.com/runner:1.2@sha256:${DIGEST}`)).toBe(true);
    expect(pinned('registry.example.com/runner:latest')).toBe(false);
    expect(pinned(`registry.example.com/runner@sha256:${DIGEST.slice(1)}`)).toBe(false);
    expect(pinned(`registry.example.com/run,ner@sha256:${DIGEST}`)).toBe(false);
    expect(pinned(`registry.example.com/run ner@sha256:${DIGEST}`)).toBe(false);
  });

  it('name each field the gear would refuse, a token only while none is kept', () => {
    expect(problemsOf(formOf(stored()), true)).toEqual([]);
    expect(problemsOf(formOf(stored()), false)).toEqual(['problem_token']);
    expect(problemsOf({ ...formOf(stored()), cluster_token: 'eyJtoken' }, false)).toEqual([]);
    expect(problemsOf(formOf(null), false)).toEqual([
      'problem_url',
      'problem_ca',
      'problem_token',
      'problem_runner_image',
      'problem_job_image',
    ]);
  });
});

describe('where the settings come from', () => {
  it('is said by the source the gear answers', () => {
    expect(sourceKey(stored())).toBe('source_stored');
    expect(sourceKey(stored({ source: 'environment' }))).toBe('source_environment');
    expect(sourceKey(stored({ source: 'none' }))).toBe('source_none');
  });
});

describe('the runners', () => {
  it('are the ready Git spaces, by name', () => {
    expect(
      runnerRows([
        request('o2', 'Globex', 'ready', 'globex'),
        request('o1', 'Acme', 'ready'),
        request('o3', 'Initech', 'pending'),
      ])
    ).toEqual([
      { organizationId: 'o1', name: 'Acme', giteaOrg: null },
      { organizationId: 'o2', name: 'Globex', giteaOrg: 'globex' },
    ]);
  });

  it('are ready, registered and starting, or absent', () => {
    expect(runnerState({ namespace: 'studio-ci-o1', ready: true, registered: 1 })).toBe('ready');
    expect(runnerState({ namespace: 'studio-ci-o1', ready: false, registered: 1 })).toBe('starting');
    expect(runnerState({ namespace: 'studio-ci-o1', ready: false, registered: 0 })).toBe('absent');
  });
});
