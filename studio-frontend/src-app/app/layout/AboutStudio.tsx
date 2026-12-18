/**
 * About this Studio
 *
 * Which build of every part runs here, so a bug report — or a look at a
 * stand — answers "which build is this?": the portal's own build (its
 * image's `/version.json`), and what the backend says is deployed
 * (`GET /studio-assembly/v1/versions`): its build, the Helm chart, the edition
 * and its kits, the images, and the platform release. Copy puts all of it on
 * the clipboard as plain text.
 *
 * Opened from the user menu, for anybody signed in. Mounted only while open,
 * so each opening reads both afresh.
 */

import React from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Alert, AlertDescription, AlertTitle } from '@gears-frontx/ui-kit/alert';
import { Button } from '@gears-frontx/ui-kit/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@gears-frontx/ui-kit/dialog';
import {
  DescriptionList,
  DescriptionListDetails,
  DescriptionListItem,
  DescriptionListTerm,
} from '@gears-frontx/ui-kit/description-list';
import { toast } from '@gears-frontx/ui-kit/toast';
import { Copy, TriangleAlert } from 'lucide-react';
import { AssemblyApiService, type DeployedVersions } from '@/app/api/AssemblyApiService';
import { env, productNameOf } from '@/app/config/env';
import { useShellText } from '@/app/i18n/shellTranslations';
import { messageOf } from './OrganizationAccessGate';
import {
  buildReport,
  commitsDiffer,
  imageLabel,
  imageRef,
  readPortalBuild,
  type PortalBuild,
} from './buildVersions';

/** A read in flight, answered, or failed with what to show. */
type Read<T> = { state: 'loading' } | { state: 'done'; value: T } | { state: 'failed'; message: string };

const Row: React.FC<{ term: string; children: React.ReactNode; mono?: boolean }> = ({ term, children, mono }) => (
  <DescriptionListItem>
    <DescriptionListTerm>{term}</DescriptionListTerm>
    <DescriptionListDetails typography={mono ? 'mono' : 'body'} className="break-all">
      {children}
    </DescriptionListDetails>
  </DescriptionListItem>
);

const Section: React.FC<{ title: string; children: React.ReactNode }> = ({ title, children }) => (
  <section className="flex flex-col gap-2">
    <h3 className="text-label font-medium text-muted-foreground">{title}</h3>
    {children}
  </section>
);

const AboutStudioContent: React.FC = () => {
  const t = useShellText();
  const failed = t('about_failed');
  const [portal, setPortal] = React.useState<Read<PortalBuild | null>>({ state: 'loading' });
  const [versions, setVersions] = React.useState<Read<DeployedVersions>>({ state: 'loading' });

  React.useEffect(() => {
    const abort = new AbortController();
    readPortalBuild(abort.signal)
      .then((value) => {
        if (!abort.signal.aborted) setPortal({ state: 'done', value });
      })
      .catch((failure: unknown) => {
        if (!abort.signal.aborted) setPortal({ state: 'failed', message: messageOf(failure, failed) });
      });
    const read = apiRegistry.has(AssemblyApiService)
      ? apiRegistry.getService(AssemblyApiService).versions.fetch({ staleTime: 0 })
      : Promise.reject(new Error(failed));
    read
      .then((value) => {
        if (!abort.signal.aborted) setVersions({ state: 'done', value });
      })
      .catch((failure: unknown) => {
        if (!abort.signal.aborted) setVersions({ state: 'failed', message: messageOf(failure, failed) });
      });
    return () => abort.abort();
  }, [failed]);

  const portalBuild = portal.state === 'done' ? portal.value : null;
  const deployed = versions.state === 'done' ? versions.value : null;
  const unknown = t('about_unknown');

  const copy = () => {
    const product = deployed ? productNameOf(deployed.edition) : env.productName;
    const report = `${product}\n${buildReport(portalBuild, deployed)}`;
    const clipboard = navigator.clipboard;
    if (!clipboard) {
      toast.add({ title: t('about_copy_failed') });
      return;
    }
    clipboard.writeText(report).then(
      () => toast.add({ title: t('about_copied') }),
      () => toast.add({ title: t('about_copy_failed') })
    );
  };

  return (
    <div className="flex flex-col gap-5">
      {deployed && commitsDiffer(portalBuild?.commit, deployed.backend.commit) && (
        <Alert data-about-mismatch>
          <TriangleAlert aria-hidden="true" />
          <AlertTitle>{t('about_mismatch_title')}</AlertTitle>
          <AlertDescription>{t('about_mismatch_body')}</AlertDescription>
        </Alert>
      )}

      <Section title={t('about_portal')}>
        {portal.state === 'loading' ? (
          <p className="text-body text-muted-foreground">{t('about_loading')}</p>
        ) : portal.state === 'failed' ? (
          <p className="text-body text-muted-foreground">{portal.message}</p>
        ) : portalBuild === null ? (
          <p className="text-body text-muted-foreground">{t('about_portal_unknown')}</p>
        ) : (
          <DescriptionList orientation="horizontal" size="sm">
            <Row term={t('about_commit')} mono>
              {portalBuild.commit ?? unknown}
            </Row>
            <Row term={t('about_ref')}>{portalBuild.source_ref ?? unknown}</Row>
            <Row term={t('about_built')}>{portalBuild.built_at ?? unknown}</Row>
          </DescriptionList>
        )}
      </Section>

      {versions.state === 'loading' && <p className="text-body text-muted-foreground">{t('about_loading')}</p>}
      {versions.state === 'failed' && (
        <p role="alert" className="text-body text-destructive">
          {versions.message}
        </p>
      )}

      {deployed && (
        <>
          <Section title={t('about_backend')}>
            <DescriptionList orientation="horizontal" size="sm">
              <Row term={t('about_commit')} mono>
                {deployed.backend.commit ?? t('about_local_build')}
              </Row>
              <Row term={t('about_ref')}>{deployed.backend.source_ref ?? unknown}</Row>
              <Row term={t('about_built')}>{deployed.backend.built_at ?? unknown}</Row>
              <Row term={t('about_version')} mono>
                {deployed.backend.version}
              </Row>
              <Row term={t('about_features')}>
                {deployed.backend.features.length > 0 ? deployed.backend.features.join(', ') : t('about_none')}
              </Row>
            </DescriptionList>
          </Section>

          <Section title={t('about_deployment')}>
            <DescriptionList orientation="horizontal" size="sm">
              <Row term={t('about_edition')}>{productNameOf(deployed.edition)} ({deployed.edition})</Row>
              <Row term={t('about_chart')} mono>
                {deployed.chart
                  ? [deployed.chart.name, deployed.chart.version].filter(Boolean).join(' ') || unknown
                  : t('about_no_chart')}
              </Row>
              {deployed.chart?.app_version && (
                <Row term={t('about_app_version')} mono>
                  {deployed.chart.app_version}
                </Row>
              )}
              {deployed.chart?.revision != null && (
                <Row term={t('about_revision')} mono>
                  {deployed.chart.revision}
                </Row>
              )}
            </DescriptionList>
          </Section>

          <Section title={t('about_images')}>
            {deployed.images.length === 0 ? (
              <p className="text-body text-muted-foreground">{t('about_no_images')}</p>
            ) : (
              <DescriptionList orientation="horizontal" size="sm">
                {deployed.images.map((image) => (
                  <Row key={`${image.component}:${image.name}`} term={imageLabel(image)} mono>
                    {imageRef(image)}
                  </Row>
                ))}
              </DescriptionList>
            )}
          </Section>

          <Section title={t('about_kits')}>
            {deployed.kits.length === 0 ? (
              <p className="text-body text-muted-foreground">{t('about_none')}</p>
            ) : (
              <DescriptionList orientation="horizontal" size="sm">
                {deployed.kits.map((kit) => (
                  <Row key={kit.slug} term={kit.slug} mono>
                    {kit.version ?? unknown} · {kit.level}
                  </Row>
                ))}
              </DescriptionList>
            )}
          </Section>

          {deployed.upstreams.length > 0 && (
            <Section title={t('about_upstreams')}>
              <DescriptionList orientation="horizontal" size="sm">
                {deployed.upstreams.map((upstream) => (
                  <Row key={upstream.name} term={upstream.name} mono>
                    {[upstream.version, upstream.commit].filter(Boolean).join(' · ')}
                  </Row>
                ))}
              </DescriptionList>
            </Section>
          )}
        </>
      )}

      <DialogFooter>
        <Button
          icon={<Copy />}
          onClick={copy}
          disabled={portal.state === 'loading' || versions.state === 'loading'}
          data-about-copy
        >
          {t('about_copy')}
        </Button>
      </DialogFooter>
    </div>
  );
};

/** The dialog, opened by the user menu's About this Studio. */
export const AboutStudioDialog: React.FC<{ open: boolean; onOpenChange: (open: boolean) => void }> = ({
  open,
  onOpenChange,
}) => {
  const t = useShellText();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent closeLabel={t('about_close')} className="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t('about_title', { product: env.productName })}</DialogTitle>
          <DialogDescription>{t('about_description')}</DialogDescription>
        </DialogHeader>
        {open && <AboutStudioContent />}
      </DialogContent>
    </Dialog>
  );
};

AboutStudioDialog.displayName = 'AboutStudioDialog';
