// The packages `run-mfe-type-checks.mjs --only=<pkg,...>` type-checks.

/**
 * The projects `only` names, each by its folder name (as the runner prints
 * it) or its package.json name, in the projects' order. A name that matches
 * no project throws: a typo must not turn into "nothing to check". An empty
 * `only` selects nothing.
 * @template {{ name: string, packageName: string }} P
 * @param {P[]} projects
 * @param {string[]} only
 * @returns {P[]}
 */
export function selectOnly(projects, only) {
  const known = new Set(projects.flatMap((project) => [project.name, project.packageName]));
  const unknown = only.filter((name) => !known.has(name));
  if (unknown.length > 0) {
    throw new Error(`--only names no package with a type-check: ${unknown.join(', ')}.`);
  }
  const wanted = new Set(only);
  return projects.filter((project) => wanted.has(project.name) || wanted.has(project.packageName));
}
