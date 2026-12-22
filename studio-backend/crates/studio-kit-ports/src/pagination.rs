//! One list-pagination contract for the Studio REST surface, kits' included.
//!
//! Every collection endpoint takes the same two query parameters and reports
//! the same total, so a caller that can page one list can page all of them:
//!
//! ```text
//! ?offset=<0..>&limit=<1..=200, default 50>   ->   { <items>, total }
//! ```
//!
//! `total` counts the matches across every page (filters applied, pagination
//! not), so a client can render "N of M" and knows another page exists exactly
//! when `offset + returned < total`. There is no cursor: these collections are
//! sorted by a stable key and re-read cheaply, and an offset survives a client
//! reload in a way an opaque cursor does not. `/studio-artifact-ingest/v1/nodes`
//! predates this module and additionally accepts a legacy `cursor`; new
//! endpoints do not grow one.
//!
//! The one exception by design is a project's activity feed
//! (`/studio-artifact-ingest/v1/activity`): `?limit=&cursor=`, 100 by
//! default and at most [`MAX_LIMIT`], answering `next_cursor` until the last
//! page (studio-web#1077). It runs newest first and grows at its head, so an
//! offset would shift under a reader between two pages; a cursor names the
//! last event read, and the page after it is one bounded read.
//!
//! [`page_of`] slices a collection the handler has already materialised. That
//! bounds the RESPONSE, not the read — a handler whose store can page natively
//! should push `offset`/`limit` down instead of calling this.

/// Page size used when the caller does not ask for one. Matches the default
/// `/studio-artifact-ingest/v1/nodes` has served since it was written.
pub const DEFAULT_LIMIT: usize = 50;

/// Ceiling on `limit`. A larger value is clamped rather than refused: a client
/// asking for "everything" should get a large page and an honest `total`, not
/// a 400 it has no way to anticipate.
pub const MAX_LIMIT: usize = 200;

/// The `?offset=&limit=` pair, flattened into an endpoint's own query struct:
///
/// ```ignore
/// #[derive(serde::Deserialize)]
/// pub struct ObjectsQuery {
///     #[serde(default)]
///     pub r#type: Option<String>,
///     #[serde(flatten)]
///     pub page: PageQuery,
/// }
/// ```
#[derive(Debug, Default, Clone, Copy, serde::Deserialize)]
pub struct PageQuery {
    /// Zero-based index of the first item to return. Past the end yields an
    /// empty page and the real `total`, not an error.
    #[serde(default, deserialize_with = "number_or_numeric_string")]
    pub offset: Option<usize>,
    /// Number of items to return, clamped to `1..=`[`MAX_LIMIT`].
    #[serde(default, deserialize_with = "number_or_numeric_string")]
    pub limit: Option<usize>,
}

/// Accept `20` and `"20"` for the same parameter, and treat `?limit=` as unset.
///
/// This is what makes `#[serde(flatten)]` usable. `axum::extract::Query`
/// decodes through `serde_urlencoded`, which coerces `"20"` to a number only
/// while deserializing a field directly; a flattened struct is buffered first
/// and the value reaches the inner type still a string, so a plain
/// `Option<usize>` fails with `invalid type: string "20", expected usize` —
/// a 400 on every paged request that carries a filter.
fn number_or_numeric_string<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize as _;

    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum NumberOrString {
        Number(usize),
        Text(String),
    }

    match Option::<NumberOrString>::deserialize(deserializer)? {
        None => Ok(None),
        Some(NumberOrString::Number(value)) => Ok(Some(value)),
        Some(NumberOrString::Text(text)) => {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            text.parse().map(Some).map_err(serde::de::Error::custom)
        }
    }
}

impl PageQuery {
    /// Requested page size, defaulted and clamped.
    #[must_use]
    pub fn limit(self) -> usize {
        self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
    }

    /// Requested start offset, defaulted to the first item.
    #[must_use]
    pub fn offset(self) -> usize {
        self.offset.unwrap_or(0)
    }
}

/// Slice one page out of an already-materialised, already-sorted collection.
///
/// Returns the page and the total length before slicing — callers report that
/// as `total` so the client can page without a second request.
#[must_use]
pub fn page_of<T>(items: Vec<T>, page: PageQuery) -> (Vec<T>, u32) {
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let start = page.offset().min(items.len());
    let end = start.saturating_add(page.limit()).min(items.len());
    let mut items = items;
    items.truncate(end);
    (items.split_off(start), total)
}
