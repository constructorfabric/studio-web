/** `check` (a detector's verdict on a document) or `comment` (what a person said). */
export type ActivityEventKind = 'check' | 'comment';

/** One thing that happened to a project (`ActivityEventDto`, studio-artifact-ingest). */
export interface ActivityEvent {
  id: string;
  kind: ActivityEventKind;
  /** What happened, in the product's words. */
  event: string;
  /** What it happened to: a document, or the issue a comment is on. */
  subject: string;
  /** Who or what did it; a detector is a "who" here. */
  by: string;
  /** RFC 3339, or null. An undated row sorts last, not first. */
  recorded?: string | null;
  /** The detector's own word for how it went, when there is one. */
  severity?: string | null;
  /** The entry of the feed's `included.documents` it happened to. */
  document_id?: string | null;
  /** `by` is an automation account: a CI bot, an app, a project access token. */
  by_bot?: boolean;
  /** A comment's opening words. */
  text?: string | null;
  /** Where the comment is on its provider. */
  url?: string | null;
}

/** What an event happened to (`ActivityDocumentDto`): sent once per feed. */
export interface ActivityDocument {
  id: string;
  /** A merge request is a `pull_request`; `item` is a target the sync did not keep. */
  kind: 'pull_request' | 'issue' | 'item' | 'document';
  number?: number | null;
  title?: string | null;
  url?: string | null;
  /** The repository's path on its provider (`group/repo`). */
  repo?: string | null;
  state?: string | null;
}

/** `GET /studio-artifact-ingest/v1/activity` (`ActivityFeedListDto`): one page of the feed. */
export interface ActivityFeed {
  /** The page's events, newest first. */
  items: ActivityEvent[];
  /** Every event of the feed, as its first page counted them. */
  total: number;
  /** What the items refer to; absent from a server older than the field. */
  included?: { documents?: ActivityDocument[] };
  /** Where the next, older page starts; absent on the last page (and from a server that does not page). */
  next_cursor?: string | null;
}
