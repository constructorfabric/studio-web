import { describe, expect, it } from 'vitest';
import { specsProjectOpened } from './specsScopeSlice';
import reducer, { decisionSettled, decisionStarted, proposedTypes } from './typeDecisionSlice';

describe('type decisions in flight', () => {
  it('holds each binding once while its decision is sent, and lets it go when it settles', () => {
    let state = reducer(undefined, decisionStarted('b-1'));
    state = reducer(state, decisionStarted('b-2'));
    state = reducer(state, decisionStarted('b-1'));
    expect(state.pending).toEqual(['b-1', 'b-2']);
    expect(reducer(state, decisionSettled('b-1')).pending).toEqual(['b-2']);
  });

  it('forgets them with the project', () => {
    const state = reducer(undefined, decisionStarted('b-1'));
    expect(reducer(state, specsProjectOpened('p-2')).pending).toEqual([]);
    expect(reducer(state, specsProjectOpened(null)).pending).toEqual([]);
  });
});

describe('the proposed types to confirm', () => {
  const PROPOSED = [{ id: 'b-1', name: 'design.md', typeName: 'Design Document' }];

  it('are what the list wrote last, and none before its first load', () => {
    expect(reducer(undefined, { type: 'init' }).proposed).toBeNull();
    const state = reducer(undefined, proposedTypes(PROPOSED));
    expect(state.proposed).toEqual(PROPOSED);
    expect(reducer(state, proposedTypes(null)).proposed).toBeNull();
  });

  it('are forgotten with the project', () => {
    const state = reducer(undefined, proposedTypes(PROPOSED));
    expect(reducer(state, specsProjectOpened('p-2')).proposed).toBeNull();
  });
});
