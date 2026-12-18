/**
 * "Share project" (ADR-0086 Amendment 1): a vendor's whole project with one
 * company organization. The company is chosen once; the gear's proposal
 * (`GET /studio-vendor-code/v1/share-plan`) then fills a table with every
 * repository of the project and the company repository it goes to
 * (`<space owner>/<name>`), each row's name and ref editable; the product's
 * name, whether a repository made is private, and the artifacts offered sit
 * under it. "Share project" sends `POST /studio-vendor-code/v1/project-shares`
 * with only the rows changed: the same call the `project_share_project` MCP
 * tool makes.
 *
 * Opened from a company's entry ("Share again"), the company is fixed and the
 * plan carries the live share's names, so a repository keeps its company
 * repository across versions.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Field,
  FieldDescription,
  FieldLabel,
  Input,
  NativeSelect,
  NativeSelectOption,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@gears-frontx/ui-kit';
import type { Tenant } from '@constructor-studio/mfe-shared';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import type { SharePlan } from '../../api/types';
import {
  planOptions,
  rowViews,
  shareProjectBody,
  shareable,
  type RowEdits,
  type ShareOptions,
} from '../../model/sharedWith';
import { errText, type Text } from '../vendor-snapshots/text';
import styles from '../vendor-snapshots/VendorSnapshotsScreen.module.css';

interface Props {
  open: boolean;
  /** The vendor's organization. */
  org: { id: string; name: string };
  /** The organizations the caller sees; null while read. */
  orgs: Tenant[] | null;
  projectId: string;
  /** Shared again: the company, fixed. */
  companyId?: string;
  t: Text;
  container: React.RefObject<HTMLDivElement | null>;
  onClose: () => void;
  /** A version was queued: the list is read again. */
  onShared: () => void;
}

export function ShareProjectDialog({ open, container, ...props }: Props) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && props.onClose()}>
      {open && (
        <DialogContent container={container} size="lg" closeLabel={props.t('close')} className={styles.dialog}>
          <ShareProjectForm {...props} />
        </DialogContent>
      )}
    </Dialog>
  );
}

type Sent = { kind: 'idle' } | { kind: 'sending' } | { kind: 'sent'; version: number; company: string };

function ShareProjectForm({ org, orgs, projectId, companyId, t, onClose, onShared }: Omit<Props, 'open' | 'container'>) {
  const api = apiRegistry.getService(VendorCodeApiService);
  const others = (orgs ?? []).filter((o) => o.id !== org.id);
  const [picked, setPicked] = useState(companyId ?? '');
  const company = picked || (others.length === 1 ? others[0].id : '');
  /** The plan, with the company it was read for. */
  const [planRead, setPlanRead] = useState<{ companyId: string; plan: SharePlan } | null>(null);
  const [planError, setPlanError] = useState<string | null>(null);
  const [edits, setEdits] = useState<RowEdits>({});
  /** The person's options, once they touched one; else the plan's. */
  const [options, setOptions] = useState<ShareOptions | null>(null);
  const [sent, setSent] = useState<Sent>({ kind: 'idle' });
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!company) return;
    let live = true;
    api
      .sharePlan({ projectId, companyId: company })
      .fetch({ staleTime: 0 })
      .then((plan) => {
        if (!live || !plan) return;
        setPlanError(null);
        setPlanRead({ companyId: company, plan });
      })
      .catch((e: unknown) => {
        if (live) setPlanError(errText(e));
      });
    return () => {
      live = false;
    };
  }, [api, projectId, company]);

  const plan = planRead?.companyId === company ? planRead.plan : null;
  const opts = options ?? (plan ? planOptions(plan) : { artifacts: [], private: true, productName: '' });
  const rows = plan ? rowViews(plan, edits) : [];
  const ready = shareable(plan, edits) && sent.kind === 'idle';
  const editRow = (fullPath: string, patch: { name?: string; gitRef?: string }) =>
    setEdits((e) => ({ ...e, [fullPath]: { ...e[fullPath], ...patch } }));
  const setOpts = (patch: Partial<ShareOptions>) => setOptions({ ...opts, ...patch });

  const submit = async () => {
    if (!plan || !ready) return;
    setError(null);
    setSent({ kind: 'sending' });
    try {
      const accepted = await api.shareProject.fetch(shareProjectBody(plan, edits, opts));
      setSent({ kind: 'sent', version: accepted.version.number, company: plan.company_name });
      onShared();
    } catch (e) {
      setSent({ kind: 'idle' });
      setError(errText(e));
    }
  };

  const companyName = (id: string) => orgs?.find((o) => o.id === id)?.name ?? plan?.company_name ?? id;

  return (
    <section className={styles.dialogBody} data-share-project-dialog>
      <DialogHeader>
        <DialogTitle>{t('share_dialog_title')}</DialogTitle>
        <DialogDescription>{t('share_dialog_hint', { org: org.name })}</DialogDescription>
      </DialogHeader>
      {error && (
        <p role="alert" className={styles.error}>
          {error}
        </p>
      )}
      {sent.kind === 'sent' ? (
        <p role="status" data-share-sent={sent.version}>
          {t('shared_version', { number: sent.version, company: sent.company })}
        </p>
      ) : (
        <>
          <Field>
            <FieldLabel htmlFor="vs-share-company">{t('company')}</FieldLabel>
            {companyId ? (
              <p className={styles.strong} data-share-company={companyId}>
                {companyName(companyId)}
              </p>
            ) : others.length > 0 ? (
              <NativeSelect
                id="vs-share-company"
                value={company}
                onChange={(e) => {
                  setPicked(e.target.value);
                  setEdits({});
                  setOptions(null);
                }}
                data-share-company-picker
              >
                <NativeSelectOption value="">{t('choose')}</NativeSelectOption>
                {others.map((o) => (
                  <NativeSelectOption key={o.id} value={o.id}>
                    {o.name}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
            ) : (
              <>
                <Input
                  id="vs-share-company"
                  value={picked}
                  placeholder={t('company_id')}
                  onChange={(e) => setPicked(e.target.value.trim())}
                  data-share-company-id
                />
                <FieldDescription>{t('no_companies')}</FieldDescription>
              </>
            )}
          </Field>

          {planError && (
            <p role="alert" className={styles.error} data-plan-error>
              {planError}
            </p>
          )}
          {company && !plan && !planError && <p className={styles.muted}>{t('reading')}</p>}
          {plan && (
            <>
              {plan.share_id && (
                <p className={styles.muted} data-share-again-note>
                  {t('again_note', { company: plan.company_name })}
                </p>
              )}
              {!plan.git_space_owner && (
                <p role="alert" className={styles.error} data-plan-no-space>
                  {t('plan_no_space', { company: plan.company_name })}
                </p>
              )}
              <Table data-share-rows>
                <TableHeader>
                  <TableRow>
                    <TableHead>{t('col_vendor_repository')}</TableHead>
                    <TableHead>{t('ref')}</TableHead>
                    <TableHead>{t('col_company_repository')}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.map((r) => (
                    <TableRow key={r.fullPath} data-share-row={r.fullPath}>
                      <TableCell>
                        <code className={styles.code}>{r.fullPath}</code>
                      </TableCell>
                      <TableCell>
                        <Input
                          aria-label={t('ref_of', { repository: r.fullPath })}
                          value={r.gitRef}
                          aria-invalid={r.problem === 'ref' || undefined}
                          onChange={(e) => editRow(r.fullPath, { gitRef: e.target.value })}
                          data-row-ref={r.fullPath}
                        />
                      </TableCell>
                      <TableCell>
                        <span className={styles.cellStack}>
                          <span className={styles.control}>
                            {plan.git_space_owner && <code className={styles.code}>{plan.git_space_owner}/</code>}
                            <Input
                              aria-label={t('name_of', { repository: r.fullPath })}
                              value={r.name}
                              aria-invalid={r.problem === 'name' || r.problem === 'duplicate' || undefined}
                              onChange={(e) => editRow(r.fullPath, { name: e.target.value })}
                              data-row-name={r.fullPath}
                            />
                          </span>
                          {r.problem && (
                            <span className={styles.fieldError} data-row-problem={r.problem}>
                              {t(r.problem === 'ref' ? 'problem_git_ref' : `problem_${r.problem}`)}
                            </span>
                          )}
                        </span>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
              <FieldDescription>{t('target_taken_hint')}</FieldDescription>
              <Field>
                <FieldLabel htmlFor="vs-share-label">{t('label')}</FieldLabel>
                <Input
                  id="vs-share-label"
                  value={opts.productName}
                  onChange={(e) => setOpts({ productName: e.target.value })}
                  data-share-label
                />
                <FieldDescription>{t('product_name_hint')}</FieldDescription>
              </Field>
              <label className={styles.control}>
                <Switch
                  size="sm"
                  checked={opts.private}
                  onCheckedChange={(on) => setOpts({ private: on })}
                  data-share-private
                />
                {t('private')}
              </label>
              {plan.offered.map((kind) => (
                <label key={kind} className={styles.control}>
                  <Switch
                    size="sm"
                    checked={opts.artifacts.includes(kind)}
                    onCheckedChange={(on) =>
                      setOpts({
                        artifacts: on ? [...opts.artifacts, kind] : opts.artifacts.filter((k) => k !== kind),
                      })
                    }
                    data-share-artifact={kind}
                  />
                  {t(`artifact_${kind}`)}
                </label>
              ))}
            </>
          )}
        </>
      )}
      <DialogFooter>
        {sent.kind === 'sent' ? (
          <Button onClick={onClose} data-share-close>
            {t('close')}
          </Button>
        ) : (
          <>
            <Button variant="outline" onClick={onClose}>
              {t('cancel')}
            </Button>
            <Button onClick={() => void submit()} disabled={!ready} data-share-submit>
              {sent.kind === 'sending' ? t('sharing') : t('share_submit')}
            </Button>
          </>
        )}
      </DialogFooter>
    </section>
  );
}
