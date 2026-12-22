//! One list-pagination contract for the Studio REST surface.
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

// The pair and its rules are a kit's port too (`studio_kit_ports::pagination`):
// a kit's list takes the same `?offset=&limit=` as the core's.
pub use studio_kit_ports::pagination::{DEFAULT_LIMIT, MAX_LIMIT, PageQuery, page_of};

#[cfg(test)]
mod tests {
    use super::*;

    fn q(offset: Option<usize>, limit: Option<usize>) -> PageQuery {
        PageQuery { offset, limit }
    }

    #[test]
    fn defaults_to_the_first_fifty() {
        let page = q(None, None);
        assert_eq!(page.offset(), 0);
        assert_eq!(page.limit(), DEFAULT_LIMIT);
    }

    #[test]
    fn limit_is_clamped_not_refused() {
        assert_eq!(q(None, Some(0)).limit(), 1);
        assert_eq!(q(None, Some(10_000)).limit(), MAX_LIMIT);
    }

    #[test]
    fn slices_the_requested_window_and_reports_the_full_total() {
        let items: Vec<u32> = (0..10).collect();
        let (page, total) = page_of(items, q(Some(3), Some(4)));
        assert_eq!(page, vec![3, 4, 5, 6]);
        assert_eq!(total, 10);
    }

    #[test]
    fn a_short_last_page_is_not_padded() {
        let items: Vec<u32> = (0..10).collect();
        let (page, total) = page_of(items, q(Some(8), Some(50)));
        assert_eq!(page, vec![8, 9]);
        assert_eq!(total, 10);
    }

    #[test]
    fn an_offset_past_the_end_is_an_empty_page_with_the_real_total() {
        let items: Vec<u32> = (0..10).collect();
        let (page, total) = page_of(items, q(Some(99), None));
        assert!(page.is_empty());
        assert_eq!(total, 10);
    }

    /// Guards the `#[serde(flatten)]` embedding used by the endpoints that
    /// carry filters of their own. `axum::extract::Query` decodes through
    /// `serde_urlencoded`, whose support for flattened structs is the one
    /// thing that would make `?offset=&limit=` parse as absent instead of
    /// erroring — a silent "always page one" regression.
    #[derive(Debug, serde::Deserialize)]
    struct Filtered {
        #[serde(default)]
        r#type: Option<String>,
        #[serde(flatten)]
        page: PageQuery,
    }

    fn parse(query: &str) -> Filtered {
        let uri: axum::http::Uri = format!("http://x/list?{query}").parse().expect("uri");
        axum::extract::Query::<Filtered>::try_from_uri(&uri)
            .expect("the extractor decodes the query")
            .0
    }

    #[test]
    fn a_flattened_page_decodes_out_of_a_query_string() {
        let q = parse("type=issue&offset=20&limit=5");
        assert_eq!(q.r#type.as_deref(), Some("issue"));
        assert_eq!(q.page.offset(), 20);
        assert_eq!(q.page.limit(), 5);
    }

    #[test]
    fn a_query_carrying_only_filters_still_gets_the_default_page() {
        let q = parse("type=issue");
        assert_eq!(q.page.offset(), 0);
        assert_eq!(q.page.limit(), DEFAULT_LIMIT);
    }

    #[test]
    fn an_empty_parameter_reads_as_unset_rather_than_a_400() {
        let q = parse("type=issue&offset=&limit=");
        assert_eq!(q.page.offset(), 0);
        assert_eq!(q.page.limit(), DEFAULT_LIMIT);
    }

    #[test]
    fn a_non_numeric_page_parameter_is_rejected() {
        let uri: axum::http::Uri = "http://x/list?limit=lots".parse().expect("uri");
        assert!(axum::extract::Query::<Filtered>::try_from_uri(&uri).is_err());
    }

    #[test]
    fn an_empty_collection_pages_to_nothing() {
        let (page, total) = page_of(Vec::<u32>::new(), q(None, None));
        assert!(page.is_empty());
        assert_eq!(total, 0);
    }
}
