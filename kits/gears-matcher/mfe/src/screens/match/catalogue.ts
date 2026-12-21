/**
 * The engine's gear catalogue, as Gear match reads it: read once per screen;
 * null while it is read. The Project product kit's map and configurator read
 * the same route (its `src/screens/product/catalogue.ts`), so one answer in
 * the shared query cache serves both.
 */

import { useEffect, useState } from 'react';
import { indexCatalogue, type CatalogueIndex } from '../../model/catalogue';
import { errText, useMatcherApi } from '../common';

export type Catalogue = { index: CatalogueIndex } | { error: string } | null;

export function useGearCatalogue(): Catalogue {
  const matcherApi = useMatcherApi();
  const [read, setRead] = useState<Catalogue>(null);
  useEffect(() => {
    let live = true;
    matcherApi
      .gearboxCatalogue()
      .then((r) => live && setRead({ index: indexCatalogue(r.catalogue) }))
      .catch((e: unknown) => live && setRead({ error: errText(e) }));
    return () => {
      live = false;
    };
  }, [matcherApi]);
  return read;
}
