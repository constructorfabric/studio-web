/** One object of `POST /studio-domain-model/v1/query`, as the Timeline reads it. */
export interface DomainObject {
  id: string;
  entity?: string;
  value: Record<string, unknown>;
}
