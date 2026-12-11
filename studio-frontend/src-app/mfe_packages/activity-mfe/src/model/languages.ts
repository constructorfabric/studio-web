/**
 * What the Overview's language bar draws from `GET
 * /studio-artifact-ingest/v1/sources/languages`: the code languages
 * (programming and markup, as GitHub's bar shows them) with percents that add
 * up to exactly 100, the rest folded into "Other", and the config and prose
 * languages named apart.
 */

export type LanguageKind = 'programming' | 'markup' | 'data' | 'prose';

export interface LanguageShare {
  name: string;
  kind: LanguageKind | string;
  bytes: number;
  files: number;
  share: number;
}

export interface SourceLanguages {
  clone_url: string;
  full_path: string;
  /** `counted`, or `never` before the source has a checkout on the server. */
  state: 'counted' | 'never' | string;
  commit?: string | null;
  computed_at?: string | null;
  total_bytes: number;
  languages: LanguageShare[];
}

export interface SourceLanguagesList {
  items: SourceLanguages[];
  total: number;
  /** The project as a whole: every counted source's summed. */
  project: { languages: LanguageShare[] };
}

/** One segment of the bar. `name` is null for "Other". */
export interface BarSegment {
  name: string | null;
  bytes: number;
  /** One decimal; every segment's together are exactly 100. */
  percent: number;
  color: string;
}

/**
 * GitHub linguist's colors for the languages the backend names
 * (`languages.rs`); a language not here is drawn in {@link FALLBACK_COLOR}.
 */
export const LANGUAGE_COLORS: Record<string, string> = {
  Assembly: '#6E4C13',
  Astro: '#ff5a03',
  Batchfile: '#C1F12E',
  C: '#555555',
  'C#': '#178600',
  'C++': '#f34b7d',
  CMake: '#DA3434',
  CSS: '#663399',
  Clojure: '#db5855',
  Dart: '#00B4AB',
  Dockerfile: '#384d54',
  EJS: '#a91e50',
  Elixir: '#6e4a7e',
  Erlang: '#B83998',
  'F#': '#b845fc',
  Go: '#00ADD8',
  Groovy: '#4298b8',
  HCL: '#844FBA',
  HTML: '#e34c26',
  Handlebars: '#f7931e',
  Haskell: '#5e5086',
  Java: '#b07219',
  JavaScript: '#f1e05a',
  Julia: '#a270ba',
  'Jupyter Notebook': '#DA5B0B',
  Kotlin: '#A97BFF',
  Less: '#1d365d',
  Lua: '#000080',
  Makefile: '#427819',
  Nix: '#7e7eff',
  'Objective-C': '#438eff',
  'Objective-C++': '#6866fb',
  PHP: '#4F5D95',
  PLpgSQL: '#336790',
  Perl: '#0298c3',
  PowerShell: '#012456',
  Pug: '#a86454',
  Python: '#3572A5',
  R: '#198CE7',
  Razor: '#512be4',
  Ruby: '#701516',
  Rust: '#dea584',
  SCSS: '#c6538c',
  Sass: '#a53b70',
  Scala: '#c22d40',
  Shell: '#89e051',
  Solidity: '#AA6746',
  Starlark: '#76d275',
  Stylus: '#ff6347',
  Svelte: '#ff3e00',
  Swift: '#F05138',
  TeX: '#3D6117',
  Twig: '#c1d026',
  TypeScript: '#3178c6',
  'Vim Script': '#199f4b',
  'Visual Basic .NET': '#945db7',
  Vue: '#41b883',
  Zig: '#ec915c',
};

/** A language without a color of its own, and "Other": the theme's muted ink. */
export const FALLBACK_COLOR = 'var(--muted-foreground)';

export const colorOf = (name: string | null): string => (name !== null && LANGUAGE_COLORS[name]) || FALLBACK_COLOR;

/** The languages a headline names: code, not config or documentation. */
export const isCode = (l: LanguageShare): boolean => l.kind === 'programming' || l.kind === 'markup';

/**
 * `values` as percents of their sum, one decimal, adding up to exactly 100:
 * each is floored to a tenth and the tenths left over go to the biggest
 * remainders (ties to the earlier one). All zero when the sum is.
 */
export function percents(values: number[]): number[] {
  const total = values.reduce((a, b) => a + b, 0);
  if (total <= 0) return values.map(() => 0);
  const tenths = values.map((v) => (v * 1000) / total);
  const floors = tenths.map(Math.floor);
  let left = 1000 - floors.reduce((a, b) => a + b, 0);
  const order = tenths.map((t, i) => ({ i, rest: t - Math.floor(t) })).sort((a, b) => b.rest - a.rest || a.i - b.i);
  for (const { i } of order) {
    if (left <= 0) break;
    floors[i] += 1;
    left -= 1;
  }
  return floors.map((f) => f / 10);
}

/**
 * The bar of `languages`: its code languages biggest first, the first
 * `max` by name and the rest as one "Other" segment. Empty when it has no
 * code at all.
 */
export function codeBar(languages: LanguageShare[], max = 6): BarSegment[] {
  const code = languages.filter(isCode).sort((a, b) => b.bytes - a.bytes || a.name.localeCompare(b.name));
  if (code.length === 0) return [];
  const named = code.length > max + 1 ? code.slice(0, max) : code;
  const otherBytes = code.slice(named.length).reduce((a, l) => a + l.bytes, 0);
  const parts: Array<{ name: string | null; bytes: number }> = named.map((l) => ({ name: l.name, bytes: l.bytes }));
  if (otherBytes > 0) parts.push({ name: null, bytes: otherBytes });
  const pct = percents(parts.map((p) => p.bytes));
  return parts.map((p, i) => ({
    ...p,
    percent: pct[i],
    color: colorOf(p.name),
  }));
}

/** The config and prose languages, biggest first, by name. */
export function otherKinds(languages: LanguageShare[], max = 4): string[] {
  return languages
    .filter((l) => !isCode(l))
    .sort((a, b) => b.bytes - a.bytes)
    .slice(0, max)
    .map((l) => l.name);
}

/** `72.3%`, and `<0.1%` for a segment with bytes that rounds to nothing. */
export function formatPercent(segment: Pick<BarSegment, 'percent' | 'bytes'>, locale?: string): string {
  if (segment.percent === 0) return segment.bytes > 0 ? '<0.1%' : '0%';
  return `${segment.percent.toLocaleString(locale, { maximumFractionDigits: 1 })}%`;
}
