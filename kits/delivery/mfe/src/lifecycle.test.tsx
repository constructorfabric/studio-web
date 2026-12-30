import { describe, expect, it, vi } from 'vitest';
import { OrganizationProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'infrastructure-mfe-app' } }));
vi.mock('./screens/infrastructure/InfrastructureScreen', () => ({ InfrastructureScreen: () => null }));
vi.mock('./screens/research/ResearchScreen', () => ({ ResearchScreen: () => null }));
vi.mock('./screens/connection-uses/ConnectionUses', () => ({ ConnectionUses: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { InfrastructureScreen } from './screens/infrastructure/InfrastructureScreen';
import { ResearchScreen } from './screens/research/ResearchScreen';
import { ConnectionUses } from './screens/connection-uses/ConnectionUses';
import infrastructure from './lifecycle';
import research from './researchLifecycle';
import connectionUses from './connectionUsesLifecycle';

describe('infrastructure-mfe lifecycles', () => {
  it('bind the kit app to each entry the shell mounts: Infrastructure, Research and the Connections screen’s slot', () => {
    expectLifecycleApp([infrastructure, research, connectionUses], 'infrastructure-mfe-app');
  });

  it('draw their own screen, the two screens under the organization in scope with the bridge', () => {
    const bridge = { id: 'bridge' };
    expect(lifecycleContent(infrastructure, bridge)).toEqual({
      types: [OrganizationProvider, InfrastructureScreen],
      props: { bridge },
    });
    expect(lifecycleContent(research, bridge)).toEqual({ types: [OrganizationProvider, ResearchScreen], props: { bridge } });
    expect(lifecycleContent(connectionUses).types).toEqual([ConnectionUses]);
  });
});
