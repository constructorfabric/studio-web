import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { apiRegistry } from '@gears-frontx/react';
import { ConnectorsApiService, type GitSpaceStatusDto } from '@constructor-studio/mfe-shared';
import { GIT_SPACE_POLL_MS, gitSpaceView, stillMoving } from '../model/gitSpace';

export interface GitSpaceState {
  status: GitSpaceStatusDto | null;
  loading: boolean;
  /** The request being sent. */
  asking: boolean;
  /** Why asking failed, as thrown. */
  askError: unknown;
  ask: () => Promise<void>;
}

/**
 * The organization's Git space (ADR-0087): its status, read again while a
 * request is on its way, and the owner's request. A status that cannot be
 * read hides the panel rather than failing the screen: the list below still
 * works without it.
 */
export function useGitSpace(organizationId: string | null | undefined): GitSpaceState {
  const connectors = apiRegistry.getService(ConnectorsApiService);
  const reading = connectors.gitSpace({ organizationId: organizationId ?? '' });
  const { data, isLoading, refetch } = useQuery({
    queryKey: reading.key,
    queryFn: ({ signal }) => reading.fetch({ signal }),
    enabled: Boolean(organizationId),
    retry: false,
    refetchInterval: (query) =>
      stillMoving(gitSpaceView((query.state.data as GitSpaceStatusDto | undefined) ?? null)) ? GIT_SPACE_POLL_MS : false,
  });
  const [asking, setAsking] = useState(false);
  const [askError, setAskError] = useState<unknown>(null);

  const ask = async () => {
    if (!organizationId) return;
    setAsking(true);
    setAskError(null);
    try {
      await connectors.requestGitSpace.fetch({ organization_id: organizationId });
      await refetch();
    } catch (error) {
      setAskError(error);
    } finally {
      setAsking(false);
    }
  };

  return { status: data ?? null, loading: isLoading, asking, askError, ask };
}
