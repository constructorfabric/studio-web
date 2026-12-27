import { contributionLifecycle } from './contributionLifecycle';
import { SourcesWatchRoot } from './SourcesWatchRoot';

/** The watch over the open project (`project.frame`). */
export default contributionLifecycle(SourcesWatchRoot);
