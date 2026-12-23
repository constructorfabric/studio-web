import { useCallback, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Skeleton } from '@gears-frontx/ui-kit';
import { PullApi, type Target } from '../../api/PullApi';
import { usePullText } from '../../i18n';
import { pullLink, safeLink } from '../../model/links';
import { useRead } from '../../shared/useRead';
import styles from './pulls.module.css';

export function ReviewPage({ target }: { target: Target }) {
  const { t } = usePullText();
  const [version, refresh] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [body, setBody] = useState('');
  const [event, setEvent] = useState('approve');
  const [style, setStyle] = useState('merge');
  const { project_id, source, number } = target;
  const api = apiRegistry.getService(PullApi);
  const get = useCallback(
    () => api.get({ project_id, source, number }).fetch({ staleTime: 0 }),
    [api, project_id, source, number],
  );
  const diff = useCallback(
    () => api.diff({ project_id, source, number }).fetch({ staleTime: 0 }),
    [api, project_id, source, number],
  );
  const { data, error: readError } = useRead(get, version);
  const files = useRead(diff, version);
  const back = <a href={pullLink()}>{t('title')}</a>;
  if (readError)
    return (
      <div>
        {back}
        <p role="alert">{readError}</p>
        <Button onClick={() => refresh((v) => v + 1)}>{t('retry')}</Button>
      </div>
    );
  if (!data) return <Skeleton />;
  const pr = data.result;
  const href = safeLink(pr.url);
  const open = ['open', 'opened'].includes(pr.state);
  async function act(action: 'comment' | 'review' | 'merge') {
    setBusy(true);
    setError('');
    try {
      await api.change(action).fetch({ ...target, sha: pr.sha, body, event, style });
      setBody('');
      refresh((v) => v + 1);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className={styles.stack}>
      {back}
      <header>
        <h2>
          #{pr.number} {pr.title}
        </h2>
        <div className={styles.row}>
          <Badge>{pr.state}</Badge>
          <span>{pr.author}</span>
          <code>
            {pr.head} → {pr.base}
          </code>
          <a href={href} target="_blank" rel="noreferrer">
            {pr.provider}
          </a>
        </div>
      </header>
      <section className={styles.card}>
        <h3>
          {t('checks')} · {pr.sha.slice(0, 10)}
        </h3>
        {!pr.checks?.length && t('unknown')}
        {pr.checks?.map((check, i) => (
          <div className={styles.row} key={i}>
            <Badge>{check.state}</Badge>
            <a href={safeLink(check.url)}>{check.name}</a>
          </div>
        ))}
      </section>
      <section className={styles.card}>
        <h3>{t('files')}</h3>
        {files.error && <p role="alert">{files.error}</p>}
        {files.data &&
          (files.data.result.sha === pr.sha
            ? files.data.result.diff.files.map((file) => (
                <div key={file.path} className={styles.row}>
                  <code>{file.path}</code>
                  <span>
                    +{file.additions ?? '–'} −{file.deletions ?? '–'}
                  </span>
                </div>
              ))
            : t('retry'))}
        <a href={href} target="_blank" rel="noreferrer">
          {t('full')}
        </a>
      </section>
      <section className={styles.card}>
        <h3>{t('discussion')}</h3>
        {[...pr.discussion.reviews, ...pr.discussion.comments].map((note, i) => (
          <article key={i}>
            <b>{note.author}</b> {note.state}
            <p>{note.body}</p>
          </article>
        ))}
        <textarea aria-label={t('body')} value={body} onChange={(e) => setBody(e.target.value)} rows={4} />
        <div className={styles.row}>
          <Button disabled={busy || !body.trim()} onClick={() => void act('comment')}>
            {t('comment')}
          </Button>
          <select aria-label={t('review')} value={event} onChange={(e) => setEvent(e.target.value)}>
            {['approve', 'request_changes', 'comment'].map((k) => (
              <option key={k} value={k}>
                {t(k)}
              </option>
            ))}
          </select>
          <Button disabled={busy || !open || (event !== 'approve' && !body.trim())} onClick={() => void act('review')}>
            {t('review')}
          </Button>
        </div>
      </section>
      <section className={styles.card}>
        <div className={styles.row}>
          <select aria-label={t('style')} value={style} onChange={(e) => setStyle(e.target.value)}>
            {['merge', 'squash', 'rebase']
              .filter((s) => pr.provider !== 'gitlab' || s !== 'rebase')
              .map((s) => (
                <option key={s} value={s}>
                  {t(s)}
                </option>
              ))}
          </select>
          <Button disabled={busy || !open || !data.merge_through_studio} onClick={() => void act('merge')}>
            {t('merge')}
          </Button>
          {!data.merge_through_studio && (
            <>
              <span>{data.refusal || t('disabled')}</span>
              <a href={href} target="_blank" rel="noreferrer">
                {t('host')} {pr.provider}
              </a>
            </>
          )}
        </div>
      </section>
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
