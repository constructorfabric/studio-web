import 'reflect-metadata';

// The descriptors place widgets by id, and importing those ids drags in the
// widgets themselves — React, mermaid, the editor stack. What is under test is
// the ARRANGEMENT, so the placed views stand in for themselves.
jest.mock('./studio-contribution', () => ({
    DEFAULT_LAYOUT: [
        { id: 'studio.orca', area: 'right' },
        { id: 'studio:audit', area: 'bottom' }
    ]
}));
// Same stand-in the explorer suite uses: the real navigator widget wants the
// frontend application config before a single test runs.
jest.mock('@theia/navigator/lib/browser/navigator-widget', () => ({
    FILE_NAVIGATOR_ID: 'files'
}));
jest.mock('./analyze-widget', () => ({ AnalyzeWidget: { ID: 'studio:analyze' } }));
jest.mock('./orca-widget', () => ({ OrcaWidget: { ID: 'studio.orca' } }));
jest.mock('./workspace-graph-widget', () => ({ WorkspaceGraphWidget: { ID: 'studio:workspace-graph' } }));

import { DOCUMENTS_PERSPECTIVE_ID, FULL_PERSPECTIVE_ID, ORCA_PERSPECTIVE_ID, WORKBENCH_PERSPECTIVE_ID } from '../common/studio-modes';
import { StudioPerspectiveContribution } from './studio-perspectives';

function register() {
    const registered = new Map<string, any>();
    new StudioPerspectiveContribution().registerPerspectives({
        registerPerspective: (descriptor: any) => registered.set(descriptor.id, descriptor)
    } as never);
    return registered;
}

describe('Studio workbench modes', () => {
    it('offers its modes, and no leftover stub beside them', () => {
        const registered = register();
        expect([...registered.keys()].sort()).toEqual(
            [DOCUMENTS_PERSPECTIVE_ID, FULL_PERSPECTIVE_ID, ORCA_PERSPECTIVE_ID, WORKBENCH_PERSPECTIVE_ID, 'studio.glasshouse', 'studio.specification'].sort(),
        );
        expect([...registered.values()].map(d => d.label)).toEqual(
            expect.arrayContaining(['Workbench', 'Documents', 'Orca', 'Full']),
        );
    });

    it('places chat beside a specification and closes the other panels', () => {
        const specification = register().get('studio.specification');
        expect(specification?.viewPlacements.get('plugin-view-container:workbench.view.extension.openchamber')).toBe('left');
        expect(specification?.chromeOptions).toEqual({ collapseAreas: ['right', 'bottom'] });
    });

    it('starts Glasshouse with all side panels collapsed', () => {
        const glasshouse = register().get('studio.glasshouse');
        expect(glasshouse?.primaryViews?.left).toBeUndefined();
        expect(glasshouse?.chromeOptions).toEqual({ collapseAreas: ['left', 'right', 'bottom'] });
    });

    it('lays Agent development out as agents beside changes: the changes on the rail side, the agents where every mode keeps them', () => {
        const orca = register().get(ORCA_PERSPECTIVE_ID);
        expect([...orca.viewPlacements.entries()]).toEqual([
            ['studio.orca', 'right'],
            ['scm-view-container', 'left'],
        ]);
        expect(orca.primaryViews).toEqual({ left: 'scm-view-container', right: 'studio.orca' });
        expect(orca.chromeOptions).toEqual({ collapseAreas: ['bottom'] });
    });

    it('takes over Theia’s own default id rather than adding a third entry', () => {
        // registerPerspective is keyed by id, so this REPLACES the built-in
        // "Default". A session that never switches then behaves as it always
        // did, and the picker offers two real choices instead of one and a stub.
        expect(WORKBENCH_PERSPECTIVE_ID).toBe('default');
        expect(register().has('default')).toBe(true);
    });

    it('lays the workbench out the way a fresh session already does', () => {
        // One source for both, or the layout a session builds and the layout
        // the mode restores drift apart.
        const workbench = register().get(WORKBENCH_PERSPECTIVE_ID);
        expect([...workbench.viewPlacements.entries()]).toEqual([
            ['studio.orca', 'right'],
            ['studio:audit', 'bottom'],
        ]);
        expect(workbench.primaryViews).toEqual({ right: 'studio.orca' });
        // Nothing is collapsed: the bottom is where Git Operations, Analyze and
        // Audit live, so collapsing it would put the commit surface out of
        // reach — which is what it did.
        expect(workbench.chromeOptions).toBeUndefined();
        expect(workbench.viewPlacements.get('studio:audit')).toBe('bottom');
    });

    it('clears the flanks for writing, and keeps findings one click away', () => {
        const documents = register().get(DOCUMENTS_PERSPECTIVE_ID);
        expect(documents.chromeOptions).toEqual({ collapseAreas: ['right', 'bottom'] });
        // The document list is the explorer — markdown only, labelled by each
        // file's own H1 (ExplorerPresentationService).
        expect(documents.viewPlacements.get('files')).toBe('left');
        expect(documents.primaryViews).toEqual({ left: 'files' });
        // Placed but collapsed: a finding belongs to a document, so the view is
        // out of the way rather than absent.
        expect(documents.viewPlacements.get('studio:analyze')).toBe('bottom');
        expect(documents.viewPlacements.has('studio.orca')).toBe(false);
    });
});
