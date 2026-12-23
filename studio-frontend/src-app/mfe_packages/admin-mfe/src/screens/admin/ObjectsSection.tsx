/**
 * Admin › Objects: the screen's title and, below it, the anchor where a kit
 * draws its section (`admin.objects.content`). The graph's types and which of
 * them are components are the Components kit's: it draws them there, with its
 * own reads and words, so the screen names no kit and shows none of it where
 * the kit is not installed. Where nothing shows there, as the shell tells the
 * anchor, the screen says so in a line that names no kit.
 */

import { KitContentSlot, useOrganization } from '@constructor-studio/mfe-shared';
import { Header, useAdmin } from './common';
import styles from './Admin.module.css';

export function ObjectsSection() {
  const { t } = useAdmin();
  const { org, loading } = useOrganization();
  return (
    <>
      <Header title={t('objects_title')} />
      {loading ? (
        <p className={styles.muted}>{t('reading')}</p>
      ) : !org ? (
        <p className={styles.muted}>{t('no_org')}</p>
      ) : (
        <div data-objects-section>
          {/* The types a kit keeps (`admin.objects.content`): the kit draws them, the screen names none. */}
          <KitContentSlot
            name="admin.objects.content"
            empty={
              <p className={styles.muted} data-objects-empty>
                {t('objects_none')}
              </p>
            }
          />
        </div>
      )}
    </>
  );
}
