import { withOwnQueryCache } from '@frontx-test-utils/withOwnQueryCache';
import { act, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { FrontXProvider, i18nRegistry } from '@gears-frontx/react';
import {
  PROJECT_LIST_NAMESPACE,
  SOURCES_NAMESPACE,
  useProjectListScreenTranslations,
  useProjectListText,
  useSourcesSectionTranslations,
  useSourcesText,
} from './i18n';

vi.mock('@gears-frontx/react', (importOriginal) => withOwnQueryCache(importOriginal));

/**
 * Two things worth pinning down about the split: that a child can read without
 * being handed a `t`, and that the namespace never reaches a call site.
 */
const Child: React.FC = () => {
  const t = useProjectListText();
  return <span data-testid="child">{t('title')}</span>;
};

const Screen: React.FC = () => {
  const { isLoaded, error } = useProjectListScreenTranslations();
  return (
    <>
      <span data-testid="loaded">{String(isLoaded)}</span>
      <span data-testid="error">{error ? error.message : 'none'}</span>
      <Child />
    </>
  );
};

/** A section whose dictionary lives in its own folder. */
const Sections: React.FC = () => {
  const sources = useSourcesSectionTranslations();
  const sourcesText = useSourcesText();
  return <span data-testid="sources">{sources.isLoaded ? sourcesText('connect_source') : ''}</span>;
};

async function mount(node: React.ReactElement = <Screen />) {
  const { mfeApp } = await import('./init');
  await act(async () => {
    await i18nRegistry.setLanguage('en' as never);
  });
  render(
    <FrontXProvider app={mfeApp}>{node}</FrontXProvider>
  );
}

describe('screen translation split', () => {
  it('composes the framework namespace so call sites keep bare keys', () => {
    // The screenset/screen pair the loading hook is given has to agree with the
    // namespace the reading hook prefixes, and the framework builds the former
    // out of sight — this is the one place the two are compared.
    expect(PROJECT_LIST_NAMESPACE).toBe('screen.projects.list');
    expect(SOURCES_NAMESPACE).toBe('screen.projects.sources');
  });

  it('lets a child read the screen dictionary with no `t` passed to it', async () => {
    await mount();

    // The load is an effect awaiting a dynamic import; poll rather than guess
    // how many microtask turns the import chain takes.
    await waitFor(() => expect(screen.getByTestId('loaded').textContent).toBe('true'));
    expect(screen.getByTestId('error').textContent).toBe('none');
    // Child never received a prop; it resolved 'title' through the registry.
    expect(screen.getByTestId('child').textContent).toBe('Projects');
  });

  it("loads the Sources section's own dictionary", async () => {
    await mount(<Sections />);

    await waitFor(() => {
      expect(screen.getByTestId('sources').textContent).toBe('Connect source');
    });
  });
});
