import React from 'react';
import { providerIconUrl } from '@constructor-studio/mfe-shared';
import { iconFor } from '../../../model/connection';
import styles from '../ConnectionListScreen.module.css';

/**
 * The provider's mark: the one its driver brings (a kit's provider, ADR-0079),
 * else the core's own for its providers, else the generic plug. `title` rather
 * than a label: the name is already in the cell beside it, and repeating it to
 * a screen reader is noise.
 */
export const ProviderGlyph: React.FC<{ code: string; label: string; icon?: string | null }> = ({
  code,
  label,
  icon,
}) => {
  const own = providerIconUrl(icon);
  if (own) {
    return (
      <span className={styles.rowGlyph} title={label} aria-hidden>
        <span
          className={styles.ownGlyph}
          data-provider-icon={code}
          style={{ '--provider-icon': own } as React.CSSProperties}
        />
      </span>
    );
  }
  const Icon = iconFor(code);
  return (
    <span className={styles.rowGlyph} title={label} aria-hidden>
      {/* eslint-disable-next-line react-hooks/static-components -- iconFor hands back a module-level lucide icon, the same one per code */}
      <Icon size={16} strokeWidth={1.3} />
    </span>
  );
};

ProviderGlyph.displayName = 'ProviderGlyph';
