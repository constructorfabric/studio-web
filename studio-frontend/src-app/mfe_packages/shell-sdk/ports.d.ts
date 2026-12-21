/**
 * The shell's ports (ADR-0079 §4, the portal's side), as a kit's part in the
 * shell (`kits/<slug>/shell`) fills them (ports.js). The shell declares each
 * port and reads it where it needs it; it never names who fills it.
 */

/** How the editor's screen addresses an artifact kind it opens (`presentation.opens`). */
export type ArtifactAddress = 'path' | 'workspace';

export type EditorTheme = 'light' | 'dark';

/** Who is at the keyboard. */
export interface EditorViewer {
  sub: string;
  name?: string;
  email?: string;
  kind: 'person';
}

/** What the IDE is greeted with, read afresh for every greeting so a late one carries what is current. */
export interface EditorGreeting {
  theme: EditorTheme;
  workspaceId: string;
  apiToken?: string;
  workspaceName?: string;
  viewer?: EditorViewer;
}

/**
 * The IDE the session runs and what it can do, as the backend's session says
 * (`ide`). `null`: a backend from before the field, whose only IDE could do
 * everything.
 */
export interface EditorRuntime {
  id: string;
  capabilities: readonly string[];
}

/** An artifact for the IDE to open, with how the editor's screen addresses its kind (`presentation.opens`). */
export interface EditorOpen {
  kind: string;
  /** The file's path from the workspace root (`path`), or the item's id (`workspace`). */
  ref: string;
  address: ArtifactAddress;
  /** The workspace that stores the item (`workspace` only). */
  workspaceId?: string;
  title?: string;
}

/** One studio-events event, as the shell's live channel hears it. */
export interface EditorLiveEvent {
  kind: string;
  subjectType: string;
  subjectId: string;
  payload: unknown;
}

/** What the shell hands the kit for one frame. */
export interface EditorConnection {
  frame: HTMLIFrameElement;
  /** The project whose session the frame shows. */
  projectId: string;
  runtime: EditorRuntime | null;
  greeting(): EditorGreeting;
  /** The IDE answered: once for each document the frame loads. */
  onAnswer(): void;
  /** The frame loaded again after an answer; its new document has not answered yet. */
  onReload(): void;
  /** The IDE asks the portal to open an artifact. */
  onOpenArtifact(kind: string, ref: string): void;
  /** Hears the live channel while the frame is connected; the returned function stops. */
  listen(listener: (event: EditorLiveEvent) => void): () => void;
}

/** The kit's side of one frame. */
export interface EditorChannel {
  open(target: EditorOpen): void;
  theme(theme: EditorTheme): void;
  /** A renewed token goes with the viewer: a token without one makes the IDE forget who is at the keyboard. */
  token(apiToken: string, viewer?: EditorViewer, workspaceName?: string): void;
  dispose(): void;
}

export type EditorConnect = (connection: EditorConnection) => EditorChannel;

/**
 * The address the editor's frame loads, from the one the session answered,
 * on the shell's edition (`env.edition`): what the IDE reads off its address
 * beyond the session's, such as the layout it opens in. Without the port the
 * frame loads the session's address as it is.
 */
export type EditorUrl = (sessionUrl: string, edition: string | undefined) => string;

/**
 * A project source whose last clone or fetch failed (#1071): the IDE opens
 * without it, or not at all, so the status over the editor says which and why
 * while it waits.
 */
export interface EditorCloneProblem {
  /** `owner/repo`. */
  repository: string;
  /** `branch_not_found`, `provider_refused`, …; the backend's sentence when the portal has no words for it. */
  cause: string | null;
  causeText: string | null;
  action: string | null;
  actionText: string | null;
  /** The branch, for `branch_not_found`; the host's answer otherwise. */
  detail: string | null;
}

/** A project source with its last clone or fetch: done, failed (and why), or not yet. */
export interface EditorSourceClone extends EditorCloneProblem {
  state: 'cloned' | 'failed' | 'never';
}

export interface ShellPorts {
  /**
   * A project's sources, each with its last clone (cloned, failed and why, or
   * not yet), for the editor's loader; [] when nothing is known.
   */
  'editor.cloneStatus': (projectId: string) => Promise<EditorSourceClone[]>;
  /**
   * Hand a project file to the IDE of a desktop the member holds open
   * (ADR-0027 §5); rejects when the desktop could not be told.
   */
  'desktop.openFile': (desktopSessionId: string, relativePath: string) => Promise<void>;
  /**
   * Talk to the editor's frame (ADR-0080 §4): the kit that brings the IDE
   * knows its messages; the shell only asks it to open `{ kind, ref }`.
   */
  'editor.connect': EditorConnect;
  /** The address the editor's frame loads (`EditorUrl`). */
  'editor.url': EditorUrl;
}

export type ShellPortName = keyof ShellPorts;

/** What a kit's shell module is handed: register its API services, then fill ports. */
export interface KitShellContext {
  /** Fill `port` for the kit `kit`; one kit per port, the last one wins and says so. */
  fill<K extends ShellPortName>(kit: string, port: K, value: ShellPorts[K]): void;
}

/** A kit's shell module (`kits/<slug>/shell`): its default export, run once before the API registry initializes. */
export type KitShell = (context: KitShellContext) => void;

/** Whether the runtime can do `capability`; an unknown runtime (older backend) can do everything. */
export declare function editorCan(runtime: EditorRuntime | null | undefined, capability: string): boolean;
