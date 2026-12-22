/**
 * A starter gear for a gap, as the dialog shows it before anything is
 * written. Pure.
 *
 * Copied from the Project product kit (kits/project-product/mfe:
 * `gearSlug` in src/model/scaffold.ts, `scaffoldTargetLine` in
 * src/screens/components/registryLines.ts), whose Components tab scaffolds a
 * gear the same way: a kit's MFE imports nothing of another kit's. Change the
 * two together.
 */

/**
 * `My Gear` / `my gear` / `My-Gear` → `my-gear`. Never empty: `gears/` plus
 * nothing would write into the store's own root. The server slugs again on
 * the way in, by the same rule, and its answer decides: this is a preview.
 */
export function gearSlug(value: string): string {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'capability';
}

/** Where a scaffold writes, as a person reads it: the sentence the dialog
 *  states before anything is pushed. `target` is the server's answer
 *  (`project`, `organization`, `sources`), `repo` the repository. */
export function scaffoldTargetLine(target: string | null | undefined, repo: string | null | undefined): string {
  if (!repo) {
    return "Nowhere to write yet: connect a gear repository to this project, or set the organization's on its Components page.";
  }
  switch (target) {
    case 'organization':
      return `Into the organization's gear repository ${repo}.`;
    case 'project':
      return `Into this project's gear repository ${repo}.`;
    case 'sources':
      return `Into this project's repository ${repo} (from its sources): it has no gear repository, and the organization has none set.`;
    default:
      return `Into ${repo}.`;
  }
}
