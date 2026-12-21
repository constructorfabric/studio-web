/**
 * A tab's note in place of its body, and the skeleton before it. A copy of
 * the project frame's (projects-mfe `screens/project/sections/
 * PlaceholderSection.tsx`, with its stylesheet): this kit's MFE reaches
 * nothing in the portal's folder.
 */

import React from 'react';
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle, Skeleton } from '@gears-frontx/ui-kit';
import styles from './PlaceholderSection.module.css';

export const PlaceholderSection: React.FC<{ title: string; note: string }> = ({ title, note }) => (
  <Empty className={styles.empty}>
    <EmptyHeader>
      <EmptyTitle>{title}</EmptyTitle>
      <EmptyDescription>{note}</EmptyDescription>
    </EmptyHeader>
  </Empty>
);

PlaceholderSection.displayName = 'PlaceholderSection';

export const PlaceholderSkeleton: React.FC = () => (
  <div className={styles.skeleton}>
    <Skeleton className={styles.skeletonBlock} />
    <Skeleton className={styles.skeletonBlock} />
  </div>
);

PlaceholderSkeleton.displayName = 'PlaceholderSkeleton';
