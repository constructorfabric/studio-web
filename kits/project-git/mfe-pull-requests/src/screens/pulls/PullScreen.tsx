import React, { useCallback, useMemo, useState } from 'react';
import { apiRegistry, useAppDispatch, useAppSelector } from '@gears-frontx/react';
import { Badge, Button, DataGrid, Input, Skeleton, type DataGridTableColumn } from '@gears-frontx/ui-kit';
import { PullApi, type Answer, type Listing, type Pull } from '../../api/PullApi';
import { useRead } from '../../shared/useRead';
import { usePullText } from '../../i18n';
import { outcome, pullLink } from '../../model/links';
import { chooseFilter, type Filter } from '../../slices/filter';
import { ReviewPage } from './ReviewPage';
import styles from './pulls.module.css';

type Cell = { item: Pull };
function Name({ item }: Cell) {
  return (
    <a href={pullLink(item.source, item.number)}>
      #{item.number} {item.title}
    </a>
  );
}
function Status({ item }: Cell) {
  const { t } = usePullText();
  const state = outcome(item.checks);
  return (
    <Badge variant={state === 'failed' ? 'danger' : state === 'passed' ? 'success' : 'secondary'}>{t(state)}</Badge>
  );
}
function Table({ rows }: { rows: Pull[] }) {
  const { t } = usePullText();
  const columns = useMemo<DataGridTableColumn<Pull & { id: string }>[]>(
    () => [
      { id: 'title', label: t('title'), component: Name },
      {
        id: 'source',
        label: t('source'),
        component: ({ item }: Cell) => <span>{item.source}</span>,
      },
      {
        id: 'state',
        label: t('state'),
        component: ({ item }: Cell) => <span>{t(item.state)}</span>,
      },
      {
        id: 'author',
        label: t('author'),
        component: ({ item }: Cell) => <span>{item.author}</span>,
      },
      {
        id: 'reviewers',
        label: t('reviewers'),
        component: ({ item }: Cell) => <span>{item.reviewers.join(', ')}</span>,
      },
      {
        id: 'updated',
        label: t('updated'),
        component: ({ item }: Cell) => <time>{item.updated && new Date(item.updated).toLocaleString()}</time>,
      },
      { id: 'checks', label: t('checks'), component: Status },
    ],
    [t],
  );
  const load = useCallback(
    async () => ({
      results: rows.map((row) => ({
        ...row,
        id: `${row.source}/${row.number}`,
      })),
      total: rows.length,
    }),
    [rows],
  );
  return rows.length ? (
    <DataGrid name="pull-requests" persistent="memory" columns={columns} load={load} />
  ) : (
    <p>{t('empty')}</p>
  );
}

function Settings({ answer, project, reload }: { answer: Answer<Listing>; project: string; reload: () => void }) {
  const { t } = usePullText();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const scopes = answer.effective_rules ?? [];
  const granted =
    scopes
      .find((item) => item.scope === 'project')
      ?.rules.some(
        (rule) => rule.principal === 'person' && rule.effect === 'allow' && !Object.keys(rule.conditions).length,
      ) ?? false;
  async function change(protection?: { source: string; required_approvals: number }) {
    setError('');
    setBusy(true);
    try {
      await apiRegistry
        .getService(PullApi)
        .policy()
        .fetch({ project_id: project, ...(protection ?? { merge_through_studio: !granted }) });
      reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className={styles.card}>
      <summary>{t('settings')}</summary>
      <label>
        <input type="checkbox" checked={granted} disabled={busy || !answer.can_manage} onChange={() => void change()} />{' '}
        {t('enable')}
      </label>
      <p>{t('policyHint')}</p>
      {answer.result.sources.map(
        ({ repo, source, protection }) =>
          protection && (
            <form
              key={source}
              onSubmit={(event) => {
                event.preventDefault();
                const n = Number(new FormData(event.currentTarget).get('approvals'));
                void change({ source, required_approvals: n });
              }}
            >
              <strong>
                {repo} · {protection.branch}
              </strong>
              <p>
                {protection.restricted ? t('protectedBranch') : t('unprotected')} · {t('approvals')}{' '}
                {protection.required_approvals}
              </p>
              {answer.can_manage && (
                <>
                  <label>
                    {t('approvals')}{' '}
                    <input
                      key={protection.required_approvals}
                      name="approvals"
                      type="number"
                      required
                      min={1}
                      max={100}
                      defaultValue={protection.required_approvals || 1}
                    />
                  </label>
                  <Button type="submit" disabled={busy}>
                    {t('protect')}
                  </Button>
                </>
              )}
            </form>
          ),
      )}
      {scopes.map(({ scope, rules }) => (
        <section key={scope}>
          <strong>{scope}</strong>
          {rules.length ? (
            <ol>
              {rules.map((rule, i) => (
                <li key={i}>
                  {rule.effect} · {rule.principal}{' '}
                  {Object.keys(rule.conditions).length > 0 && <code>{JSON.stringify(rule.conditions)}</code>}
                </li>
              ))}
            </ol>
          ) : (
            ' —'
          )}
        </section>
      ))}
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

function OpenForm({ project, sources }: { project: string; sources: Listing['sources'] }) {
  const { t } = usePullText();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function submit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const field = (name: string) => String(data.get(name) ?? '').trim();
    const source = field('source');
    setBusy(true);
    try {
      const opened = await apiRegistry
        .getService(PullApi)
        .open(project, source)
        .fetch({
          title: field('title'),
          head: field('head'),
          base: field('base') || undefined,
        });
      window.location.assign(pullLink(source, opened.number));
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  }
  return (
    <details className={styles.card}>
      <summary>{t('new')}</summary>
      <form className={styles.row} onSubmit={(e) => void submit(e)}>
        <label>
          {t('source')}
          <select required name="source">
            {sources.map((s) => (
              <option key={s.source} value={s.source}>
                {s.repo}
              </option>
            ))}
          </select>
        </label>
        <label>
          {t('head')}
          <Input name="head" required />
        </label>
        <label>
          {t('base')}
          <Input name="base" />
        </label>
        <label>
          {t('subject')}
          <Input name="title" required />
        </label>
        <Button type="submit" disabled={busy || !sources.length}>
          {t('new')}
        </Button>
      </form>
      {error && <p role="alert">{error}</p>}
    </details>
  );
}

export function PullScreen({ project }: { project: string }) {
  const { t } = usePullText();
  const [page, setPage] = useState(1);
  const [version, refresh] = useState(0);
  const dispatch = useAppDispatch();
  const saved = useAppSelector((state) => state['pulls/filter']);
  const filter = saved.project === project ? saved.filter : 'all';
  const params = new URLSearchParams(window.location.search);
  const source = params.get('source');
  const repo = params.get('repo');
  const number = Number(params.get('number'));
  const load = useCallback(
    () =>
      source && number
        ? Promise.resolve(null)
        : apiRegistry.getService(PullApi).list({ project, page }).fetch({ staleTime: 0 }),
    [project, page, source, number],
  );
  const { data, error } = useRead(load, version);
  const reload = () => refresh((v) => v + 1);
  const selected = source ?? data?.result.sources.find((s) => s.repo === repo)?.source;
  if (selected && number) return <ReviewPage target={{ project_id: project, source: selected, number }} />;
  if (error)
    return (
      <p role="alert">
        {error} <Button onClick={reload}>{t('retry')}</Button>
      </p>
    );
  if (!data) return <Skeleton />;
  const { items, unavailable, sources } = data.result;
  return (
    <div className={styles.stack}>
      <OpenForm project={project} sources={sources} />
      <div className={styles.row}>
        <label>
          {t('state')}{' '}
          <select
            value={filter}
            onChange={(e) => dispatch(chooseFilter({ project, filter: e.target.value as Filter }))}
          >
            {(['all', 'open', 'merged', 'closed'] as const).map((key) => (
              <option key={key} value={key}>
                {t(key)}
              </option>
            ))}
          </select>
        </label>
        <Button onClick={reload}>{t('refresh')}</Button>
      </div>
      {unavailable.length > 0 && (
        <p role="alert">
          {t('unavailable')} {unavailable.join(', ')}
        </p>
      )}
      <Table
        key={[page, filter, version].join('/')}
        rows={items.filter((p) => filter === 'all' || p.state === filter)}
      />
      <div className={styles.row}>
        <Button disabled={page === 1} onClick={() => setPage(page - 1)}>
          {t('prev')}
        </Button>
        <span>{page}</span>
        <Button disabled={!items.length} onClick={() => setPage(page + 1)}>
          {t('next')}
        </Button>
      </div>
      <Settings answer={data} project={project} reload={reload} />
    </div>
  );
}
