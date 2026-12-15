/**
 * What `GET /studio-dependency-map/v1/map` answers (studio-dependency-map's
 * `DependencyMapDto`, kits/dependency-map/backend/src/map.rs).
 */

export type NodeKind = 'repository' | 'service' | 'app' | 'library' | 'chart' | 'pipeline' | 'compose';
export type EdgeKind = 'contains' | 'depends-on' | 'deployed-by';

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
  repositories: MapRepository[];
  nodes: MapNode[];
  edges: MapEdge[];
}
