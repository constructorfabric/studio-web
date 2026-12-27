import { Github, Gitlab, GitBranch, type LucideIcon } from 'lucide-react';

// The core's own source hosts; lucide has no Bitbucket mark. A kit's provider
// brings its own mark from its driver (`SourceProvider.icon`, ADR-0079), drawn
// before this map is read.
export const PROVIDER_ICONS: Record<string, LucideIcon> = {
  github: Github,
  gitlab: Gitlab,
  bitbucket: GitBranch,
};
