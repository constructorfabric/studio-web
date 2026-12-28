/**
 * What the builds made, as files a person may ask to download where build
 * protection holds them (Glasshouse, #1306): a CI run's artifact, or one file
 * of a release. Each is asked for through the IDE kit's reviewed downloads
 * (`POST /studio-theia/v1/transfers/downloads` with `output_id`, and `asset`
 * for a release's file); once a reviewer approves it, the build's outputs
 * serve it once. No IO here.
 */

import type { BuildOutput, OutputDownloadRequest } from '../api/types';

/** The guarantee that build outputs leave only through a reviewed download. */
export const TRANSFERS_REVIEWED = 'transfers-reviewed';

/** One file a person may ask for. */
export interface OutputFile {
  /** The output (`OutputDto.id`). */
  outputId: string;
  /** A release's file (`OutputAssetDto.id`); null for a CI artifact. */
  asset: string | null;
  /** The artifact's name, or the release's name and the file's. */
  name: string;
  bytes: number | null;
  kind: 'build_artifact' | 'release';
  branch: string | null;
  /** RFC 3339: when the run kept it, or the release was made. */
  createdAt: string | null;
}

/** The files the builds made, newest first as listed: a CI artifact the
 *  provider no longer keeps is left out, as a release's draft is. */
export function outputFiles(outputs: readonly BuildOutput[]): OutputFile[] {
  const files: OutputFile[] = [];
  for (const o of outputs) {
    if (o.kind === 'build_artifact') {
      if (o.expired) continue;
      files.push({
        outputId: o.id,
        asset: null,
        name: o.title,
        bytes: o.size_in_bytes ?? null,
        kind: 'build_artifact',
        branch: o.branch ?? null,
        createdAt: o.created_at ?? null,
      });
    } else if (o.kind === 'release' && !o.draft) {
      for (const a of o.assets ?? []) {
        files.push({
          outputId: o.id,
          asset: a.id,
          name: `${o.title} / ${a.name}`,
          bytes: a.size ?? null,
          kind: 'release',
          branch: o.tag ?? o.branch ?? null,
          createdAt: o.created_at ?? null,
        });
      }
    }
  }
  return files;
}

/** The caller's newest request for `file`, from their requests newest first. */
export function requestFor(
  requests: readonly OutputDownloadRequest[],
  file: Pick<OutputFile, 'outputId' | 'asset'>
): OutputDownloadRequest | null {
  return (
    requests.find((r) => r.output_id === file.outputId && (r.asset ?? null) === file.asset) ?? null
  );
}

/** What the file's row offers: ask (none yet, or the last was declined or
 *  served), wait, or download what was approved. */
export type OutputAction = 'ask' | 'waiting' | 'download';

export function actionFor(request: OutputDownloadRequest | null): OutputAction {
  if (request?.state === 'pending') return 'waiting';
  if (request?.state === 'approved') return 'download';
  return 'ask';
}

/** The reason as sent: trimmed, and absent when empty. */
export function reasonToSend(reason: string): string | undefined {
  const trimmed = reason.trim();
  return trimmed ? trimmed : undefined;
}
