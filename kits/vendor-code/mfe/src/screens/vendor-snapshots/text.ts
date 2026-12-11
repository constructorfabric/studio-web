import { errorMessage, refusalText } from '@constructor-studio/mfe-shared';
import type { useVendorSnapshotsTranslations } from '../../i18n';

export type Text = ReturnType<typeof useVendorSnapshotsTranslations>['t'];

/** The gear's own words for a refusal, else the error's message. */
export const errText = (e: unknown): string => refusalText(e) ?? errorMessage(e);
