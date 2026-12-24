import 'reflect-metadata';

import { GLASSHOUSE_PERSPECTIVE_ID, SPECIFICATION_PERSPECTIVE_ID, WORKBENCH_PERSPECTIVE_ID, DOCUMENTS_PERSPECTIVE_ID } from '../common/studio-modes';
import { PHONE_CSS, PHONE_QUERY, StudioWidgetAreaResolver, isPhoneLayout, phoneLayoutApplies } from './glasshouse-phone';

const CHAT = 'plugin-view-container:workbench.view.extension.openchamber';

describe('Glasshouse phone layout', () => {
    afterEach(() => {
        delete document.body.dataset.studioPhone;
    });

    it('applies only to the Glasshouse modes on a narrow screen', () => {
        expect(phoneLayoutApplies(true, GLASSHOUSE_PERSPECTIVE_ID)).toBe(true);
        expect(phoneLayoutApplies(true, SPECIFICATION_PERSPECTIVE_ID)).toBe(true);
        expect(phoneLayoutApplies(false, GLASSHOUSE_PERSPECTIVE_ID)).toBe(false);
        expect(phoneLayoutApplies(true, WORKBENCH_PERSPECTIVE_ID)).toBe(false);
        expect(phoneLayoutApplies(true, DOCUMENTS_PERSPECTIVE_ID)).toBe(false);
        expect(phoneLayoutApplies(true, undefined)).toBe(false);
    });

    it('is decided by width alone', () => {
        expect(PHONE_QUERY).toBe('(max-width: 640px)');
    });

    it('reads its state from the page', () => {
        expect(isPhoneLayout()).toBe(false);
        document.body.dataset.studioPhone = 'on';
        expect(isPhoneLayout()).toBe(true);
    });

    it('puts the chat in the main area on a phone, whatever the perspective pins', () => {
        const resolver = new StudioWidgetAreaResolver();
        resolver.setActivePlacementMap(new Map([[CHAT, 'right'], ['files', 'left']]));
        expect(resolver.resolveArea(CHAT, 'right')).toBe('right');
        document.body.dataset.studioPhone = 'on';
        expect(resolver.resolveArea(CHAT, 'right')).toBe('main');
        // Other views keep the perspective's placement.
        expect(resolver.resolveArea('files', 'main')).toBe('left');
    });

    it('keeps its rules under the phone flag, so a wide window is untouched', () => {
        const rules = PHONE_CSS.split('\n').filter(line => line.includes('{'));
        expect(rules.length).toBeGreaterThan(0);
        for (const rule of rules) {
            expect(rule.startsWith('body[data-studio-phone="on"]')).toBe(true);
        }
    });
});
