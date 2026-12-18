/**
 * About this Studio, without React: the portal's own build (`/version.json`,
 * written into its image at build time by `docker/version-json.sh`), whether
 * it matches the backend's, and the plain text a bug report carries.
 */

import type { DeployedImage, DeployedVersions } from '@/app/api/AssemblyApiService';

/** The portal's build, as its image says. Null fields: not passed when it was built. */
export interface PortalBuild {
  commit: string | null;
  source_ref: string | null;
  built_at: string | null;
}

const PORTAL_BUILD_URL = `${import.meta.env.BASE_URL}version.json`;

function text(value: unknown): string | null {
  return typeof value === 'string' && value.trim() !== '' ? value.trim() : null;
}

/** `/version.json` as it reads: null fields where it says nothing, `null` where it is not JSON. */
export function portalBuildOf(body: unknown): PortalBuild | null {
  if (body === null || typeof body !== 'object' || Array.isArray(body)) return null;
  const fields = body as Record<string, unknown>;
  return { commit: text(fields.commit), source_ref: text(fields.source_ref), built_at: text(fields.built_at) };
}

/**
 * The portal's build, read past every cache; `null` where the server has none
 * (the dev server answers its HTML) or it does not read.
 */
export async function readPortalBuild(signal?: AbortSignal): Promise<PortalBuild | null> {
  const response = await fetch(PORTAL_BUILD_URL, { cache: 'no-store', signal });
  if (!response.ok) return null;
  try {
    return portalBuildOf(await response.json());
  } catch {
    return null;
  }
}

/** Whether both commits are known and are not the same one. */
export function commitsDiffer(portal: string | null | undefined, backend: string | null | undefined): boolean {
  if (!portal || !backend) return false;
  return portal.trim().toLowerCase() !== backend.trim().toLowerCase();
}

/** `name:tag@digest`, the image as a person would pull it, without a registry. */
export function imageRef(image: DeployedImage): string {
  return `${image.name}${image.tag ? `:${image.tag}` : ''}${image.digest ? `@${image.digest}` : ''}`;
}

/** The component an image is, with its IDE runtime for a session's. */
export function imageLabel(image: DeployedImage): string {
  return image.runtime ? `${image.component} (${image.runtime})` : image.component;
}

const UNKNOWN = 'unknown';

/** `commit (ref, built at)`, or what is missing said as such. */
function buildLine(build: { commit?: string | null; source_ref?: string | null; built_at?: string | null }): string {
  const details = [build.source_ref, build.built_at ? `built ${build.built_at}` : null].filter(Boolean);
  const commit = build.commit ?? 'no commit (a local build)';
  return details.length > 0 ? `${commit} (${details.join(', ')})` : commit;
}

/**
 * Everything About this Studio shows, as plain text for a bug report. In
 * English whatever the portal's language: whoever fixes the bug reads it.
 */
export function buildReport(portal: PortalBuild | null, versions: DeployedVersions | null): string {
  const lines: string[] = [];
  lines.push(`Portal: ${portal ? buildLine(portal) : UNKNOWN}`);
  if (!versions) {
    lines.push(`Backend: ${UNKNOWN}`);
    return lines.join('\n');
  }
  const { backend, chart } = versions;
  const features = backend.features.length > 0 ? `, features ${backend.features.join(', ')}` : '';
  lines.push(`Backend: ${buildLine(backend)}, version ${backend.version}${features}`);
  if (commitsDiffer(portal?.commit, backend.commit)) {
    lines.push('Note: the portal and the backend were built from different commits.');
  }
  if (chart) {
    const parts = [
      [chart.name, chart.version].filter(Boolean).join(' '),
      chart.app_version ? `app ${chart.app_version}` : null,
      chart.revision != null ? `revision ${chart.revision}` : null,
    ].filter(Boolean);
    lines.push(`Chart: ${parts.join(', ')}`);
  } else {
    lines.push('Chart: none (not deployed by the Helm chart)');
  }
  lines.push(`Edition: ${versions.edition}`);
  const kits = versions.kits.map((kit) => `${kit.slug} ${kit.version ?? '?'} (${kit.level})`);
  lines.push(`Kits: ${kits.length > 0 ? kits.join(', ') : 'none'}`);
  if (versions.images.length > 0) {
    lines.push('Images:');
    for (const image of versions.images) lines.push(`  ${imageLabel(image)}: ${imageRef(image)}`);
  }
  const upstreams = versions.upstreams.map((upstream) =>
    [upstream.name, upstream.version, upstream.commit].filter(Boolean).join(' ')
  );
  if (upstreams.length > 0) lines.push(`Upstreams: ${upstreams.join(', ')}`);
  return lines.join('\n');
}
