/**
 * Files the builds made, where the edition guarantees that build outputs
 * leave only through a reviewed download (`transfers-reviewed`, Glasshouse,
 * #1306). Elsewhere it draws nothing: there a member downloads an output
 * straight from where the provider keeps it.
 *
 * - The files: `GET /studio-artifact-ingest/v1/outputs` (a CI run's
 *   artifacts, a release's files), newest first.
 * - Each file's state is the caller's newest request for it
 *   (`GET /studio-theia/v1/transfers/downloads?mine=true`): none, waiting for
 *   a reviewer, approved (Download, once, before it expires), declined (with
 *   the reviewer's note) or downloaded. A declined or downloaded file may be
 *   asked for again.
 * - Request download takes an optional reason for the reviewer and files the
 *   request (`POST /studio-theia/v1/transfers/downloads` with `output_id`, and
 *   `asset` for a release's file); the organization's reviewer decides it in
 *   the Inbox. Download asks the build's outputs for the approved file's
 *   short-lived link, which spends the approval.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';
import { Badge, Button, Input } from '@gears-frontx/ui-kit';
import { isNotFound, kitAbsent } from '@constructor-studio/mfe-shared';
import type { OutputDownloadRequest } from '../../api/types';
import {
  TRANSFERS_REVIEWED,
  actionFor,
  outputFiles,
  reasonToSend,
  requestFor,
  type OutputFile,
} from '../../model/build-outputs';
import { bytesLabel } from '../../model/research-progress';
import { ErrorLine, errText, useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

const STATE_TONE = {
  pending: 'warning',
  approved: 'success',
  declined: 'danger',
  served: 'secondary',
} as const;

export function BuildOutputs({ round }: { round: number }) {
  const { t, projectId, organizationId } = useReleases();
  const api = useApi();
  const [reviewed, setReviewed] = useState(false);
  const [files, setFiles] = useState<OutputFile[] | null>(null);
  const [requests, setRequests] = useState<OutputDownloadRequest[]>([]);
  const [error, setError] = useState<string | null>(null);

  // The edition says whether downloads of build outputs are reviewed here; a
  // failed read draws nothing, as outside Glasshouse.
  useEffect(() => {
    let live = true;
    Promise.resolve()
      .then(() => api.edition.fetch({ staleTime: 60_000 }))
      .then((e) => live && setReviewed((e.guarantees ?? []).includes(TRANSFERS_REVIEWED)))
      .catch(() => live && setReviewed(false));
    return () => {
      live = false;
    };
  }, [api]);

  // The caller's requests for this project's outputs; none until the organization is known.
  const fetchRequests = useCallback(async (): Promise<OutputDownloadRequest[]> => {
    if (!organizationId) return [];
    const list = await api.myDownloads({ organizationId }).fetch({ staleTime: 0 });
    return (list.items ?? []).filter((r) => r.project_id === projectId && r.output_id);
  }, [api, organizationId, projectId]);
  const readRequests = useCallback(() => fetchRequests().then(setRequests), [fetchRequests]);

  useEffect(() => {
    if (!reviewed) return;
    let live = true;
    api
      .outputs({ projectId })
      .fetch({ staleTime: 0 })
      .then((list) => {
        if (!live) return;
        setFiles(outputFiles(list.items ?? []));
        setError(null);
      })
      .catch((e: unknown) => {
        if (!live) return;
        // No outputs' kit, or none synced: nothing to ask for.
        setFiles([]);
        setError(kitAbsent(e, { kit: 'project-git' }) || isNotFound(e) ? null : errText(e));
      });
    fetchRequests()
      .then((list) => live && setRequests(list))
      .catch((e: unknown) => live && setError(errText(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, reviewed, round, fetchRequests]);

  if (!reviewed || files === null || (files.length === 0 && !error)) return null;
  return (
    <details className={styles.card} data-build-outputs>
      <summary className={styles.summary}>
        <b>{t('build_outputs_title')}</b> <span className={styles.muted}>{t('build_outputs_about')}</span>
      </summary>
      <div className={styles.stack}>
        {error && <ErrorLine>{error}</ErrorLine>}
        {files.map((file) => (
          <OutputRow
            key={`${file.outputId}/${file.asset ?? ''}`}
            file={file}
            request={requestFor(requests, file)}
            onChanged={readRequests}
          />
        ))}
      </div>
    </details>
  );
}

function OutputRow({
  file,
  request,
  onChanged,
}: {
  file: OutputFile;
  request: OutputDownloadRequest | null;
  onChanged: () => Promise<void>;
}) {
  const { t, language, projectId } = useReleases();
  const api = useApi();
  const [asking, setAsking] = useState(false);
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const action = actionFor(request);
  const size = useMemo(() => (file.bytes != null ? bytesLabel(file.bytes, language) : null), [file.bytes, language]);

  const act = async (what: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await what();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const send = () =>
    act(async () => {
      const why = reasonToSend(reason);
      await api.requestOutputDownload().fetch({
        project_id: projectId,
        output_id: file.outputId,
        ...(file.asset ? { asset: file.asset } : {}),
        ...(why ? { reason: why } : {}),
      });
      setAsking(false);
      setReason('');
      await onChanged();
    });

  const download = () =>
    act(async () => {
      const { url } = await api
        .outputDownload({ projectId, outputId: file.outputId, asset: file.asset })
        .fetch({ staleTime: 0 });
      window.open(url, '_blank', 'noopener,noreferrer');
      await onChanged();
    });

  return (
    <div className={styles.stack} data-build-output={file.outputId} data-build-output-asset={file.asset ?? undefined}>
      <div className={styles.row}>
        <code>{file.name}</code>
        <span className={styles.muted}>
          {t(file.kind === 'release' ? 'build_output_release' : 'build_output_artifact')}
          {file.branch ? ` · ${file.branch}` : ''}
          {size ? ` · ${size}` : ''}
        </span>
        {request && (
          <Badge variant={STATE_TONE[request.state]} data-build-output-state={request.state}>
            {t(`build_output_state_${request.state}`)}
          </Badge>
        )}
        {action === 'download' && (
          <Button size="sm" disabled={busy} onClick={() => void download()} data-build-output-download>
            {t('build_output_download')}
          </Button>
        )}
        {action === 'ask' && !asking && (
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setAsking(true)} data-build-output-ask>
            {t('build_output_request')}
          </Button>
        )}
      </div>
      {request?.state === 'declined' && request.note && (
        <span className={styles.muted}>{t('build_output_declined_note', { note: request.note })}</span>
      )}
      {action === 'download' && request?.expires_at && (
        <span className={styles.muted}>
          {t('build_output_expires', { when: new Date(request.expires_at).toLocaleString(language) })}
        </span>
      )}
      {action === 'waiting' && <span className={styles.muted}>{t('build_output_waiting')}</span>}
      {asking && (
        <div className={styles.row}>
          <Input
            value={reason}
            placeholder={t('build_output_reason')}
            aria-label={t('build_output_reason')}
            onChange={(e) => setReason(e.target.value)}
            data-build-output-reason
          />
          <Button size="sm" disabled={busy} onClick={() => void send()} data-build-output-send>
            {busy ? t('build_output_sending') : t('build_output_send')}
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setAsking(false)}>
            {t('build_output_cancel')}
          </Button>
        </div>
      )}
      {error && <ErrorLine>{error}</ErrorLine>}
    </div>
  );
}
