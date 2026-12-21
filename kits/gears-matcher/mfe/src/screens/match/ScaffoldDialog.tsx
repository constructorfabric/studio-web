/**
 * A starter gear for a gap Gear match found, drafted from the requirement's
 * passage. The skeleton is generated server-side: the dialog asks for it with
 * `dry_run` to show it and say which repository it would go to, then asks
 * again to write it. The name and what it is for can be changed before the
 * push: a draft from the specifications is a proposal, not a decision.
 *
 * Copied from the Project product kit's Components tab
 * (kits/project-product/mfe, src/screens/components/ScaffoldDialog.tsx), which
 * Gear match opened while it was drawn there; a kit's MFE imports nothing of
 * another kit's. Trimmed to how Gear match opens it: no declared capabilities
 * and no subsystem, and the problem is the PRD's own opening. Change the two
 * together.
 */

import { useEffect, useState, type RefObject } from 'react';
import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Input,
  Textarea,
} from '@gears-frontx/ui-kit';

import type { ScaffoldFile } from '../../api/client';
import { gearSlug, scaffoldTargetLine } from '../../model/scaffold';
import { useMatchTranslations } from '../../i18n';
import { errText, useMatcherApi } from '../common';
import styles from './ScaffoldDialog.module.css';

export function ScaffoldDialog({
  capability,
  projectId,
  problem: givenProblem,
  summary: givenSummary,
  useWhen: givenUseWhen,
  lead,
  container,
  onClose,
}: {
  capability: string;
  /** The project the gear is for: its route picks the repository. */
  projectId: string;
  /** What the specs ask of the gear: the PRD's own opening. */
  problem?: string;
  /** One line saying what the gear is: its manifest description. */
  summary?: string;
  /** When to reach for it: written into the description as "Use when …". */
  useWhen?: string;
  /** A line above the form saying what the gear is drafted from. */
  lead?: string;
  container: RefObject<HTMLDivElement | null>;
  onClose: () => void;
}) {
  const matcherApi = useMatcherApi();
  const { t } = useMatchTranslations();
  // What is typed, and what the preview was last asked with: the preview
  // asks the server, so it follows a field when the field is left.
  const [typedName, setTypedName] = useState(capability);
  const [typedProblem, setTypedProblem] = useState(givenProblem ?? '');
  const [typedSummary, setTypedSummary] = useState(givenSummary ?? '');
  const [typedUseWhen, setTypedUseWhen] = useState(givenUseWhen ?? '');
  const [asked, setAsked] = useState({
    name: capability,
    problem: givenProblem,
    summary: givenSummary || undefined,
    useWhen: givenUseWhen || undefined,
  });
  const capabilityName = asked.name.trim() || capability;
  const problem = asked.problem;
  const commit = () =>
    setAsked({
      name: typedName,
      problem: typedProblem.trim() || undefined,
      summary: typedSummary.trim() || undefined,
      useWhen: typedUseWhen.trim() || undefined,
    });
  const [active, setActive] = useState(0);
  const [openPr, setOpenPr] = useState(true);
  const [pushing, setPushing] = useState(false);
  const [pushErr, setPushErr] = useState<string | null>(null);
  const [result, setResult] = useState<{ branch: string; pr_url?: string | null } | null>(null);
  const [files, setFiles] = useState<ScaffoldFile[] | null>(null);
  const [where, setWhere] = useState<{ target?: string | null; repo?: string | null } | null>(null);
  const slug = gearSlug(capabilityName);

  // The preview is the server's own answer, asked for with nothing written.
  useEffect(() => {
    let alive = true;
    matcherApi
      .scaffoldGearToRepo(projectId, {
        slug: capabilityName,
        problem,
        summary: asked.summary,
        use_when: asked.useWhen,
        dry_run: true,
      })
      .then((r) => {
        if (!alive) return;
        setPushErr(null);
        setFiles(r.files);
        setWhere({ target: r.target, repo: r.repo });
      })
      .catch((e) => {
        if (alive) setPushErr(errText(e));
      });
    return () => {
      alive = false;
    };
  }, [projectId, capabilityName, problem, asked.summary, asked.useWhen, matcherApi]);

  const file = files?.[active];
  const push = async () => {
    setPushing(true);
    setPushErr(null);
    commit();
    try {
      const r = await matcherApi.scaffoldGearToRepo(projectId, {
        slug: typedName.trim() || capability,
        problem: typedProblem.trim() || undefined,
        summary: typedSummary.trim() || undefined,
        use_when: typedUseWhen.trim() || undefined,
        open_pr: openPr,
      });
      setResult({ branch: r.branch, pr_url: r.pr_url });
      if (r.repo) setWhere({ target: r.target, repo: r.repo });
    } catch (e) {
      setPushErr(errText(e));
    } finally {
      setPushing(false);
    }
  };

  return (
    <Dialog open onOpenChange={(next) => !next && !pushing && onClose()}>
      <DialogContent container={container} closeLabel={t('close')} className={styles.wide} data-scaffold>
        <DialogHeader>
          <DialogTitle>
            {t('scaffold_title')} <code>cf-gears-{slug}</code>
          </DialogTitle>
          {lead && <DialogDescription>{lead}</DialogDescription>}
        </DialogHeader>
        {!result && (
          <div className={styles.form} data-scaffold-draft>
            <label htmlFor="scaffold-name">{t('scaffold_name')}</label>
            <Input
              id="scaffold-name"
              value={typedName}
              onChange={(e) => setTypedName(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => e.key === 'Enter' && commit()}
            />
            <label htmlFor="scaffold-summary">{t('scaffold_summary')}</label>
            <Input
              id="scaffold-summary"
              value={typedSummary}
              placeholder={t('scaffold_summary_hint')}
              onChange={(e) => setTypedSummary(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => e.key === 'Enter' && commit()}
            />
            <label htmlFor="scaffold-use-when">{t('scaffold_use_when')}</label>
            <Input
              id="scaffold-use-when"
              value={typedUseWhen}
              placeholder={t('scaffold_use_when_hint')}
              onChange={(e) => setTypedUseWhen(e.target.value)}
              onBlur={commit}
              onKeyDown={(e) => e.key === 'Enter' && commit()}
            />
            <label htmlFor="scaffold-problem">{t('scaffold_for_prd')}</label>
            <Textarea
              id="scaffold-problem"
              rows={3}
              value={typedProblem}
              onChange={(e) => setTypedProblem(e.target.value)}
              onBlur={commit}
            />
          </div>
        )}
        <p className={styles.muted}>{t('scaffold_about', { name: capabilityName, slug })}</p>
        <p data-scaffold-target>
          <b>{t('scaffold_where')}</b> {where ? scaffoldTargetLine(where.target, where.repo) : t('asking')}
        </p>
        <div className={styles.row}>
          {result ? (
            <span data-scaffold-pushed>
              {t('scaffold_pushed', { branch: result.branch })}
              {result.pr_url && (
                <>
                  {' · '}
                  <a href={result.pr_url} target="_blank" rel="noreferrer">
                    {t('scaffold_open_pr')}
                  </a>
                </>
              )}
            </span>
          ) : (
            <>
              <Button type="button" onClick={() => void push()} disabled={pushing}>
                {pushing ? t('pushing') : t('push')}
              </Button>
              <label className={styles.row}>
                <Checkbox checked={openPr} onCheckedChange={(v) => setOpenPr(v === true)} />
                {t('scaffold_with_pr')}
              </label>
              {where && !where.repo && <span className={styles.muted}>{t('scaffold_needs_repo')}</span>}
            </>
          )}
          {pushErr && <span className={styles.error}>{pushErr}</span>}
        </div>
        <div className={styles.files}>
          <div className={styles.fileList}>
            {(files ?? []).map((f, i) => (
              <Button
                key={f.path}
                type="button"
                size="sm"
                variant={i === active ? 'secondary' : 'ghost'}
                onClick={() => setActive(i)}
                className={styles.fileButton}
              >
                {f.path.replace(new RegExp(`^.*/${slug}/`), '')}
              </Button>
            ))}
          </div>
          <div className={styles.detail}>
            <div className={styles.row}>
              <code className={styles.muted}>{file?.path ?? (files ? '—' : t('asking'))}</code>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={!file}
                onClick={() => file && navigator.clipboard?.writeText(file.content).catch(() => undefined)}
              >
                {t('copy')}
              </Button>
            </div>
            <pre className={styles.pre}>{file?.content ?? ''}</pre>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
