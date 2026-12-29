import React from 'react';
import { Badge } from '@gears-frontx/ui-kit';
import type { Placed } from '../../model/health';
import { familyColour, familyOf } from '../../model/picture';
import { findingKey } from '../../model/scene';
import { useSpecGraphTranslations } from '../../i18n';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

/** One finding as a line of a list: its family's colour, its gate, its title and where it is. */
export const FindingLine: React.FC<{ placed: Pick<Placed, 'path' | 'finding'> & { own?: boolean }; onPick: (key: string) => void; t: Text }> = ({
  placed: { path, finding, own = true },
  onPick,
  t,
}) => {
  const family = familyOf(finding.rule);
  const line = finding.anchor.line_start;
  return (
    <button
      type="button"
      className={styles.healthFinding}
      title={t('health_finding_open')}
      onClick={() => onPick(findingKey(finding.id))}
    >
      <span className={styles.familyDot} style={{ background: familyColour(family) }} aria-hidden />
      <span className={styles.lineText}>
        <span>
          {finding.gate === 'block' && <Badge variant="destructive">{t('gate_block')}</Badge>} {finding.title}
          {finding.decision?.decision === 'confirmed' && <Badge variant="info">{t('decided_confirmed')}</Badge>}
        </span>
        <span className={styles.muted}>
          {/* the node is the evidence here; the problem sits in another passage */}
          {!own && `${t('health_cited_here')} · ${t('health_problem_in')} `}
          <code>{path ? `${path.split('/').pop()}${line ? `:${line}` : ''}` : t('corpus')}</code> · {t(`family_${family}`)}
        </span>
      </span>
    </button>
  );
};
