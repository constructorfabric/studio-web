/**
 * What `GET /studio-dependency-map/v1/map` answers (studio-dependency-map's
 * `DependencyMapDto`, kits/dependency-map/backend/src/map.rs).
 */

export type NodeKind =
  | 'repository'
  | 'service'
  | 'app'
  | 'library'
  | 'chart'
  | 'pipeline'
  | 'compose'
  /** A CI definition the pipelines take from elsewhere (project-wide, `repo` empty). */
  | 'ci-definition'
  /** A database, broker, cache or store the parts need (project-wide, `repo` empty). */
  | 'infrastructure';
export type EdgeKind = 'contains' | 'depends-on' | 'deployed-by' | 'includes' | 'uses' | 'calls';

export interface MapFile {
  /** The project source's name. */
  repo: string;
  path: string;
  role: string;
}

export interface MapNode {
  id: string;
  kind: NodeKind;
  name: string;
  repo: string;
  path: string;
  stack: string[];
  description?: string | null;
  /** What building it makes: `container image \`orders-api\``, `static web bundle (Vite: ...)`. */
  built_as?: string | null;
  /** How it is built and deployed, in a few sentences. */
  how: string[];
  /** The infrastructure it needs, by name. */
  infrastructure: string[];
  build: MapFile[];
  deploy: MapFile[];
  environments: string[];
  files: MapFile[];
  facts: string[];
  external: string[];
  external_count: number;
}

export interface MapEdge {
  from: string;
  to: string;
  kind: EdgeKind;
  via: string;
  /** A `calls` edge guessed from the service's name alone, nothing saying it serves the path. */
  inferred?: boolean;
}

export interface MapSummary {
  title?: string | null;
  text: string;
  source: MapFile;
  docs: MapFile[];
}

export interface MapRepository {
  dir: string;
  full_path: string;
  commit?: string | null;
  synced: boolean;
  truncated: boolean;
}

export interface DependencyMap {
  project_id: string;
  summary?: MapSummary | null;
  /** The project in a few lines: its parts, how they are built and deployed, what they run on. */
  overview: string[];
  repositories: MapRepository[];
  nodes: MapNode[];
  edges: MapEdge[];
}
