/**
 * What a model read in the documents, beside the graph: a concept with what each document states
 * about it, word for word, and the contradictions between those statements (ConceptPanel); and what
 * one section states, each line leading to its concept (StatedHere).
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Skeleton } from '@gears-frontx/ui-kit';
import { refusalText } from '@constructor-studio/mfe-shared';
import { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { DocumentFindings, Facts, Stated } from '../../api/types';
import { label } from '../../model/graph';
import { byDocument, contradictionsOf } from '../../model/health';
import { useSpecGraphTranslations } from '../../i18n';
import { FindingLine } from './FindingLine';
import { typeName } from './kinds';
import styles from './SpecGraphScreen.module.css';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

const message = (e: unknown) => refusalText(e) ?? (e instanceof Error ? e.message : String(e));
/** The facts listed before the rest is asked for. */
const FEW = 8;
/** Why a statement is not in force; one that is needs no word. */
const NOT_IN_FORCE = ['proposed', 'deferred', 'superseded', 'evidence'];

function useFacts(projectId: string, key: string): { read: Facts | null; error: string | null } {
  const api = apiRegistry.getService(SpecGraphApiService);
  const [read, setRead] = useState<Facts | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    api
      .facts({ projectId, key })
      .fetch({ staleTime: 0 })
      .then((r) => live && setRead(r.answer))
      .catch((e: unknown) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, key]);
  return { read, error };
}

/** `max size: 500`, and whether that is in force. */
const Value: React.FC<{ fact: Stated; subject?: boolean; t: Text }> = ({ fact, subject = false, t }) => (
  <span>
    <span className={styles.muted}>{subject ? `${fact.subject} · ${fact.aspect}` : fact.aspect}: </span>
    {fact.value} {NOT_IN_FORCE.includes(fact.status) && <Badge variant="secondary">{t(`fact_${fact.status}`)}</Badge>}
  </span>
);

export const ConceptPanel: React.FC<{
  projectId: string;
  conceptKey: string;
  /** The findings in force; null when they could not be read. */
  stored: DocumentFindings[] | null;
  onPick: (key: string) => void;
  /** Told what it reads: the places that speak of the concept light up on the graph. */
  onRead?: (facts: Facts) => void;
  t: Text;
}> = ({ projectId, conceptKey, stored, onPick, onRead, t }) => {
  const { read, error } = useFacts(projectId, conceptKey);
  useEffect(() => {
    if (read) onRead?.(read);
  }, [read, onRead]);
  if (error) return <p className={styles.error}>{error}</p>;
  if (!read) return <Skeleton className={styles.skeleton} />;
  const documents = byDocument(read.facts);
  const contradictions = contradictionsOf(read.facts, stored ?? []);
  return (
    <>
      <Badge variant="outline" className={styles.kind}>
        {typeName('concept', t)}
      </Badge>
      <strong className={styles.path}>{read.name ?? label(conceptKey)}</strong>
      <p className={styles.muted}>{t('concept_stated', { facts: read.facts.length, documents: documents.length })}</p>
      {read.truncated && <Badge variant="warning">{t('graph_truncated')}</Badge>}
      {contradictions.length > 0 && (
        <div>
          <strong>{t('concept_contradictions', { count: contradictions.length })}</strong>
          <ul className={styles.healthList}>
            {contradictions.map((c) => (
              <li key={c.finding.id}>
                <FindingLine placed={c} onPick={onPick} t={t} />
              </li>
            ))}
          </ul>
        </div>
      )}
      {read.named_in.length > 0 && (
        <div>
          <strong>{t('concept_named_in')}</strong>
          <ul className={styles.healthList}>
            {read.named_in.map((s) => (
              <li key={s.key}>
                <button type="button" className={styles.healthFinding} title={s.key} onClick={() => onPick(s.key)}>
                  <span className={styles.lineText}>
                    § {s.name ?? label(s.key)}
                    <span className={styles.muted}>{s.path}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
      {documents.map(([path, facts]) => (
        <div key={path}>
          <strong className={styles.path} title={path}>
            {path}
          </strong>
          <ul className={styles.healthList}>
            {facts.map((f) => (
              <li key={f.key}>
                <button
                  type="button"
                  className={styles.healthFinding}
                  title={t('fact_open_section')}
                  onClick={() => onPick(f.section ?? `doc:${f.path}`)}
                >
                  <span className={styles.lineText}>
                    <Value fact={f} t={t} />
                    <span className={styles.quote}>
                      «{f.quote}»{f.line ? <code> :{f.line}</code> : null}
                    </span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </>
  );
};

/** What a section states, as a model read it: each line opens what it is about. */
export const StatedHere: React.FC<{ projectId: string; sectionKey: string; onPick: (key: string) => void; t: Text }> = ({
  projectId,
  sectionKey,
  onPick,
  t,
}) => {
  const { read, error } = useFacts(projectId, sectionKey);
  const [all, setAll] = useState(false);
  if (error) return <p className={styles.error}>{error}</p>;
  if (!read?.facts.length) return null;
  return (
    <div>
      <strong>{t('facts_stated_here', { count: read.facts.length })}</strong>
      <ul className={styles.healthList}>
        {(all ? read.facts : read.facts.slice(0, FEW)).map((f) => (
          <li key={f.key}>
            <button type="button" className={styles.healthFinding} title={t('fact_open_concept')} onClick={() => onPick(f.concept)}>
              <span className={styles.lineText}>
                <Value fact={f} subject t={t} />
              </span>
            </button>
          </li>
        ))}
      </ul>
      {read.facts.length > FEW && !all && (
        <Button size="sm" variant="link" onClick={() => setAll(true)}>
          {t('graph_more', { count: read.facts.length - FEW })}
        </Button>
      )}
    </div>
  );
};
