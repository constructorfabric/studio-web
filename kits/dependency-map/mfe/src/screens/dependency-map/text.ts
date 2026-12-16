import type { useDependencyMapTranslations } from '../../i18n';

/** The screen's text function, handed to its parts. */
export type Text = ReturnType<typeof useDependencyMapTranslations>['t'];
