/**
 * "Downloads to review": the IDE kit's block in the Inbox, above its list (the
 * shell's `organization.inbox.content` slot, #1305). The shell names no kit;
 * the Inbox's own list already shows each request as an item, and this block
 * is where a reviewer decides it.
 *
 * - Read from the gear only (`GET /studio-theia/v1/transfers/downloads?review=true`):
 *   others' pending requests in the organization on screen, the oldest first.
 *   A person who does not review, or has nothing to decide, sees nothing.
 * - Each request shows the file's path, size and SHA-256, the person's
 *   reason, when it was asked for, and how many times the person was already
 *   served the same content (a repeat needs a new approval). A file of a
 *   build's outputs, held by build protection, says which output and file;
 *   Studio has not read it, so it has no size, hash or preview here.
 * - A text file's beginning (at most 256 KiB) is read on demand
 *   (`POST …/{download_id}/preview-ticket`, then `GET …/{download_id}/preview`
 *   with the ticket, which the read spends), read-only: each read is in the
 *   organization's audit, and the gear serves it to the portal only. A binary
 *   file has none: its path, size, hash and reason are all there is.
 * - Approve answers at once; Decline asks for a note first
 *   (`POST …/{download_id}/decision`). The list is read again after either,
 *   and when the Inbox reads its own again.
 */

import { useCallback, useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Textarea } from '@gears-frontx/ui-kit';
import {
  errorMessage,
  refusalText,
  useHostChrome,
  useKitContentChanges,
  useOrganization,
  type ScreenText,
} from '@constructor-studio/mfe-shared';
import {
  TransfersApiService,
  type DecisionAction,
  type Download,
  type DownloadPreview,
} from '../../api/TransfersApiService';
import { useDownloadsTranslations } from '../../i18n';
import { byAge, decisionNote, shortHash, sizeText } from '../../model/downloads';
import styles from './Downloads.module.css';

/** The gear's own words for a refusal, else the error's message. */
const errText = (e: unknown): string => refusalText(e) ?? errorMessage(e);

export function Downloads() {
  const { containerRef, dataTheme, language } = useHostChrome();
  const { org } = useOrganization();
  const { t, loading } = useDownloadsTranslations();
  // The root is drawn even while empty: the host's chrome (direction, theme) hangs on it.
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-ide-downloads-root>
      {!loading && org && <Review key={org.id} organizationId={org.id} t={t} language={language} />}
    </div>
  );
}

/** An instant, in the reader's language. */
function when(at: string | null, language: string): string {
  if (!at) return '';
  const d = new Date(at);
  return Number.isNaN(d.getTime()) ? at : d.toLocaleString(language);
}

function Review({ organizationId, t, language }: { organizationId: string; t: ScreenText; language: string }) {
  const api = apiRegistry.getService(TransfersApiService);
  const [items, setItems] = useState<Download[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const reread = useCallback(() => setTick((n) => n + 1), []);
  /** The Inbox read its list again (Refresh, its timer): this block reads its own too. */
  const changes = useKitContentChanges('organization.inbox.content');

  useEffect(() => {
    let live = true;
    api
      .toReview({ organizationId })
      .fetch({ staleTime: 0 })
      .then(
        (list) => {
          if (!live) return;
          setItems(byAge(list?.items ?? []));
          setError(null);
        },
        (e: unknown) => {
          if (!live) return;
          setError(errText(e));
        }
      );
    return () => {
      live = false;
    };
  }, [api, organizationId, tick, changes]);

  if (error) {
    return (
      <Card className={styles.card} data-ide-downloads-failed>
        <CardContent className={styles.cardBody}>
          <h3 className={styles.subtitle}>{t('title')}</h3>
          <div className={styles.inline}>
            <span className={styles.error}>{error}</span>
            <Button size="sm" variant="outline" onClick={reread}>
              {t('retry')}
            </Button>
          </div>
        </CardContent>
      </Card>
    );
  }
  // Nothing to decide, or not a reviewer: no block at all.
  if (!items || items.length === 0) return null;
  return (
    <Card className={styles.card} data-ide-downloads>
      <CardContent className={styles.cardBody}>
        <div className={styles.inline}>
          <h3 className={styles.subtitle}>{t('title')}</h3>
          <Badge variant="warning">{t.count('waiting', items.length)}</Badge>
        </div>
        <p className={styles.about}>{t('about')}</p>
        <ul className={styles.list}>
          {items.map((d) => (
            <Request
              key={d.id}
              download={d}
              organizationId={organizationId}
              t={t}
              language={language}
              onDecided={reread}
            />
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}

function Request({
  download,
  organizationId,
  t,
  language,
  onDecided,
}: {
  download: Download;
  organizationId: string;
  t: ScreenText;
  language: string;
  onDecided: () => void;
}) {
  const api = apiRegistry.getService(TransfersApiService);
  const [preview, setPreview] = useState<DownloadPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [declining, setDeclining] = useState(false);
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState<DecisionAction | null>(null);
  const [decideError, setDecideError] = useState<string | null>(null);

  const readPreview = async () => {
    setReading(true);
    setPreviewError(null);
    try {
      // One reading, one ticket: the gear binds it to this reviewer, request and sign-in session.
      const { ticket } = await api.previewTicket(organizationId, download.id).fetch(undefined);
      setPreview(await api.preview({ organizationId, downloadId: download.id, ticket }).fetch({ staleTime: 0 }));
    } catch (e) {
      setPreviewError(errText(e));
    } finally {
      setReading(false);
    }
  };

  const decide = async (action: DecisionAction) => {
    const sent = decisionNote(action, note);
    if (sent === null) return;
    setBusy(action);
    setDecideError(null);
    try {
      await api.decide(organizationId, download.id).fetch(sent === undefined ? { action } : { action, note: sent });
      onDecided();
    } catch (e) {
      setDecideError(errText(e));
      setBusy(null);
    }
  };

  const output = download.output_id ?? null;
  return (
    <li className={styles.item} data-ide-download={download.id}>
      <div className={styles.inline}>
        <code className={styles.path}>{output ? (download.asset ?? output) : download.path}</code>
        {output ? (
          <Badge variant="secondary" data-ide-download-output>
            {t('build_output')}
          </Badge>
        ) : (
          <Badge variant="secondary">{sizeText(download.bytes)}</Badge>
        )}
        {download.already_downloaded > 0 ? (
          <Badge variant="warning" data-ide-download-repeat>
            {t.count('already_downloaded', download.already_downloaded)}
          </Badge>
        ) : (
          <Badge variant="info">{t('first_download')}</Badge>
        )}
      </div>
      <dl className={styles.facts}>
        {output ? (
          <>
            <dt>{t('output')}</dt>
            <dd>
              <code>{output}</code>
            </dd>
          </>
        ) : (
          <>
            <dt>{t('sha256')}</dt>
            <dd>
              <code title={download.sha256}>{shortHash(download.sha256)}</code>
            </dd>
          </>
        )}
        <dt>{t('requested_at')}</dt>
        <dd>{when(download.requested_at, language)}</dd>
        <dt>{t('reason')}</dt>
        <dd>{download.reason || t('no_reason')}</dd>
      </dl>

      {download.preview === 'kept' ? (
        preview ? (
          <div className={styles.preview} data-ide-download-preview>
            <pre className={styles.text}>{preview.text}</pre>
            {preview.truncated && <p className={styles.muted}>{t('preview_truncated')}</p>}
          </div>
        ) : (
          <div className={styles.inline}>
            <Button size="sm" variant="outline" disabled={reading} onClick={() => void readPreview()}>
              {reading ? t('reading') : t('show_preview')}
            </Button>
            <span className={styles.muted}>{t('preview_audited')}</span>
            {previewError && <span className={styles.error}>{previewError}</span>}
          </div>
        )
      ) : (
        <p className={styles.muted}>
          {output
            ? t('preview_output')
            : download.preview === 'binary'
              ? t('preview_binary')
              : t('preview_not_kept')}
        </p>
      )}

      {declining && (
        <div className={styles.fields}>
          <label className={styles.label} htmlFor={`note-${download.id}`}>
            {t('decline_note')}
          </label>
          <Textarea
            id={`note-${download.id}`}
            value={note}
            maxLength={2000}
            onChange={(e) => setNote(e.target.value)}
            placeholder={t('decline_note_hint')}
          />
        </div>
      )}
      <div className={styles.inline}>
        {declining ? (
          <>
            <Button
              size="sm"
              variant="destructive"
              disabled={busy !== null || decisionNote('decline', note) === null}
              onClick={() => void decide('decline')}
            >
              {busy === 'decline' ? t('deciding') : t('decline_confirm')}
            </Button>
            <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => setDeclining(false)}>
              {t('cancel')}
            </Button>
          </>
        ) : (
          <>
            <Button size="sm" disabled={busy !== null} onClick={() => void decide('approve')}>
              {busy === 'approve' ? t('deciding') : t('approve')}
            </Button>
            <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => setDeclining(true)}>
              {t('decline')}
            </Button>
          </>
        )}
        {decideError && <span className={styles.error}>{decideError}</span>}
      </div>
    </li>
  );
}
