import { familyOf } from '../../model/picture';
import { useSpecGraphTranslations } from '../../i18n';

type Text = ReturnType<typeof useSpecGraphTranslations>['t'];

/** The node types with a name of their own; any other is called by its type. */
export const NAMED = [
  'document', 'section', 'requirement', 'design_element', 'decision', 'actor', 'behavior', 'step',
  'work_item', 'repo_path', 'code_file', 'phantom_node', 'concept', 'fact',
];

const capital = (s: string) => s.charAt(0).toLocaleUpperCase() + s.slice(1);

/** What one node is, on its card: `Requirement`. */
export const typeName = (type: string, t: Text) => (NAMED.includes(type) ? t(`type_${type}`) : capital(type.replace(/_/g, ' ')));

/** What a finding is, on its card: its rule's family, `Contradictions`. */
export const kindName = (rule: string, t: Text) => capital(t(`family_${familyOf(rule)}`));
