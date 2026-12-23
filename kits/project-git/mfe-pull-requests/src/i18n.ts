import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';
const dictionaries = import.meta.glob('./screens/pulls/i18n/*.json') as TranslationModules;
export const usePullText = createScreenTranslations('project_git', 'pulls', dictionaries, './screens/pulls/i18n');
