import React from 'react';
import {
  BookOpen,
  Box,
  Briefcase,
  Code,
  Cpu,
  Database,
  FlaskConical,
  Folder,
  Globe,
  Layers,
  Rocket,
  Shield,
  type LucideIcon,
} from 'lucide-react';
import { DEFAULT_PROJECT_ICON, type ProjectGlyph, type ProjectIconChoice } from '../model/projectIcon';
import styles from './ProjectIcon.module.css';

const GLYPH: Record<ProjectGlyph, LucideIcon> = {
  folder: Folder,
  box: Box,
  rocket: Rocket,
  code: Code,
  database: Database,
  globe: Globe,
  layers: Layers,
  flask: FlaskConical,
  book: BookOpen,
  shield: Shield,
  cpu: Cpu,
  briefcase: Briefcase,
};

/** A project's icon in its colour; the default one when `icon` is null. Decorative: the name is beside it. */
export const ProjectIcon: React.FC<{ icon: ProjectIconChoice | null; size?: 'small' | 'regular' }> = ({
  icon,
  size = 'regular',
}) => {
  const shown = icon ?? DEFAULT_PROJECT_ICON;
  const Glyph = GLYPH[shown.glyph];
  return (
    <span
      className={`${styles.icon} ${size === 'small' ? styles.small : ''} ${styles[shown.color]}`}
      aria-hidden
      data-project-icon={`${shown.glyph}:${shown.color}`}
    >
      <Glyph size={size === 'small' ? 14 : 16} strokeWidth={1.5} />
    </span>
  );
};

ProjectIcon.displayName = 'ProjectIcon';
