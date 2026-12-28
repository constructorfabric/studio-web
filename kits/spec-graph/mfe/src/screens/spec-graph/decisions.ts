/** What Real, Dismiss, Restore and Label do on every surface that shows a finding. */

import type { SpecGraphApiService } from '../../api/SpecGraphApiService';
import type { FindingDecision } from '../../api/types';
import type { Decided } from '../../model/findings';
import type { FindingActions } from './FindingCard';

/** The project's stored findings, and the dismissed ones, asked for only when there are any. */
export async function storedFindings(api: SpecGraphApiService, projectId: string): Promise<Decided> {
  const read = (dismissed?: boolean) => api.findings({ projectId, dismissed }).fetch({ staleTime: 0 });
  const open = await read();
  return { open: open.items, dismissed: open.dismissed ? (await read(true)).items : [] };
}

/** `changed` hears of a decision once the gear kept it; one that did not save is the caller's to say. */
export function findingActions(
  api: SpecGraphApiService,
  projectId: string,
  changed: (fingerprint: string, to: FindingDecision | null) => void,
): Pick<FindingActions, 'onDecide' | 'onLabel'> {
  return {
    onDecide: async (f, decision, reason) => {
      if (decision) {
        await api
          .decide(projectId, f.id)
          .fetch({ decision, rule: f.rule, ...(reason ? { note: reason } : {}) });
        changed(f.id, { decision, reason, at: new Date().toISOString(), from: 'service' });
      } else {
        await api.undecide(projectId, f.id).fetch({});
        changed(f.id, null);
      }
    },
    onLabel: (f, verdict, note) => api.label(projectId, f.id).fetch({ verdict, rule: f.rule, note }),
  };
}
