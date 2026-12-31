//! The metrics board's rules, stated as tests.

use std::collections::{BTreeMap, BTreeSet};

use time::macros::{date, datetime};
use uuid::Uuid;

use super::*;

const ORG: Uuid = Uuid::from_u128(0x0);
const WS_A: Uuid = Uuid::from_u128(0xA);
const WS_B: Uuid = Uuid::from_u128(0xB);
const P1: Uuid = Uuid::from_u128(0xA1);
const P2: Uuid = Uuid::from_u128(0xB1);

fn project(id: Uuid, ws: Uuid, ws_name: &str) -> OrgProject {
    OrgProject {
        id,
        name: format!("p{id}"),
        workspace_id: ws,
        workspace_name: ws_name.into(),
    }
}

fn tree() -> Vec<OrgProject> {
    vec![project(P1, WS_A, "Alpha"), project(P2, WS_B, "Beta")]
}

#[test]
fn a_range_is_7_30_or_90_days_and_30_by_default() {
    assert_eq!(Range::parse(None), Some(Range::Month));
    assert_eq!(Range::parse(Some("7d")), Some(Range::Week));
    assert_eq!(Range::parse(Some("90d")), Some(Range::Quarter));
    assert_eq!(Range::parse(Some("365d")), None);
}

#[test]
fn a_week_is_bucketed_by_day_and_ends_today() {
    let s = span(Range::Week, datetime!(2026-11-04 15:00 UTC));
    assert_eq!(s.current_from, date!(2026 - 10 - 29));
    assert_eq!(s.to, date!(2026 - 11 - 04));
    assert_eq!(s.previous_from, date!(2026 - 10 - 22));
    assert_eq!(s.bucket, Bucket::Day);
    assert_eq!(s.buckets.len(), 7);
    assert_eq!(s.buckets[6], date!(2026 - 11 - 04));
}

#[test]
fn a_month_is_bucketed_by_monday_weeks_the_first_one_partial() {
    let s = span(Range::Month, datetime!(2026-11-04 15:00 UTC));
    assert_eq!(s.current_from, date!(2026 - 10 - 06));
    assert_eq!(s.previous_from, date!(2026 - 09 - 06));
    assert_eq!(s.bucket, Bucket::Week);
    // Mon 5 Oct … Mon 2 Nov.
    assert_eq!(s.buckets.first(), Some(&date!(2026 - 10 - 05)));
    assert_eq!(s.buckets.last(), Some(&date!(2026 - 11 - 02)));
    assert_eq!(s.buckets.len(), 5);
    // A bucket's spend is read over its own days inside the window.
    assert_eq!(
        s.bucket_window(date!(2026 - 10 - 05)),
        (
            datetime!(2026-10-06 0:00 UTC),
            datetime!(2026-10-12 0:00 UTC)
        )
    );
    assert_eq!(
        s.bucket_window(date!(2026 - 11 - 02)),
        (
            datetime!(2026-11-02 0:00 UTC),
            datetime!(2026-11-05 0:00 UTC)
        )
    );
    assert_eq!(
        s.previous_window(),
        (
            datetime!(2026-09-06 0:00 UTC),
            datetime!(2026-10-06 0:00 UTC)
        )
    );
}

#[test]
fn a_scope_is_the_organization_or_one_of_its_workspaces_or_projects() {
    let all = tree();
    let ws: BTreeSet<Uuid> = [WS_A, WS_B].into();
    assert_eq!(Scope::Organization.projects(&all, &ws).unwrap().len(), 2);
    let a = Scope::Workspace(WS_A).projects(&all, &ws).unwrap();
    assert_eq!(a.iter().map(|p| p.id).collect::<Vec<_>>(), vec![P1]);
    assert_eq!(Scope::Project(P2).projects(&all, &ws).unwrap()[0].id, P2);
    assert!(
        Scope::Project(Uuid::from_u128(0xFF))
            .projects(&all, &ws)
            .is_none()
    );
    assert!(
        Scope::Workspace(Uuid::from_u128(0xFF))
            .projects(&all, &ws)
            .is_none()
    );
}

#[test]
fn spend_sums_what_is_priced_inside_the_scope_and_names_what_is_not() {
    // As a meter says it: people's own keys are the meter's to leave out
    // (`usage/metering.rs`).
    let item = |tenant: Uuid, cost: Option<f64>, item: &str| metering_port::MeteredItem {
        tenant,
        cost,
        item: item.to_owned(),
    };
    let usage = Metered {
        currency: "EUR".into(),
        items: vec![
            item(P1, Some(10.0), "anthropic/m"),
            item(P2, Some(5.0), "anthropic/m"),
            item(P1, None, "anthropic/unpriced-model"),
        ],
    };
    let all = spent(&usage, None);
    assert!((all.total - 15.0).abs() < 1e-9);
    assert_eq!(
        all.unpriced,
        BTreeSet::from(["anthropic/unpriced-model".to_owned()])
    );
    let p1 = spent(&usage, Some(&BTreeSet::from([P1])));
    assert!((p1.total - 10.0).abs() < 1e-9);
}

#[test]
fn a_projects_spend_is_its_workspaces_and_the_rest_the_organizations() {
    let cur = BTreeMap::from([(P1, 10.0), (WS_A, 1.0), (P2, 30.0), (ORG, 2.0)]);
    let prev = BTreeMap::from([(P1, 4.0)]);
    let rows = by_workspace(ORG, "Org", &tree(), &cur, &prev);
    assert_eq!(rows[0], (WS_B, "Beta".into(), 30.0, 0.0));
    assert_eq!(rows[1], (WS_A, "Alpha".into(), 11.0, 4.0));
    assert_eq!(rows[2], (ORG, "Org".into(), 2.0, 0.0));
}

/// The kit's part is `repository_metrics`; `insight`, its old name, says
/// the same for one release (deprecated), so a reader of either sees it.
#[test]
fn the_board_says_the_repository_metrics_under_both_names() {
    let part = repository_metrics_port::absent();
    let board = OrgMetricsDto {
        organization_id: ORG.to_string(),
        scope: "organization".into(),
        scope_id: ORG.to_string(),
        range: "30d".into(),
        days: 30,
        bucket: "week".into(),
        current_from: "2026-11-21".into(),
        to: "2026-12-20".into(),
        previous_from: "2026-10-22".into(),
        previous_to: "2026-11-20".into(),
        buckets: Vec::new(),
        repositories: Vec::new(),
        projects: 0,
        project_ids: Vec::new(),
        insight: part.clone(),
        repository_metrics: part,
        costs: "hidden".into(),
        spend: None,
    };
    let json = serde_json::to_value(&board).unwrap();
    assert_eq!(json["repository_metrics"]["state"], "absent");
    assert_eq!(json["insight"], json["repository_metrics"]);
}

// ── In time, and once ────────────────────────────────────────────────────────

mod in_time {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration as StdDuration;

    use async_trait::async_trait;
    use studio_kit_ports::metering::{MeterSource, MeteredItem};
    use toolkit::client_hub::ClientHub;

    use super::*;

    fn ctx() -> SecurityContext {
        SecurityContext::builder()
            .subject_id(Uuid::from_u128(0xADA))
            .subject_tenant_id(ORG)
            .build()
            .unwrap()
    }

    /// A meter that says one priced item per window and counts how it was
    /// asked.
    struct Counting {
        windows: AtomicUsize,
        reads: AtomicUsize,
    }

    #[async_trait]
    impl MeterSource for Counting {
        async fn may_view(&self, _: &ClientHub, _: &SecurityContext, _: Uuid) -> bool {
            true
        }
        async fn spent(
            &self,
            _: &ClientHub,
            _: &SecurityContext,
            _: Uuid,
            _: OffsetDateTime,
            _: OffsetDateTime,
        ) -> anyhow::Result<Metered> {
            self.windows.fetch_add(1, Ordering::SeqCst);
            Ok(Metered {
                currency: "USD".into(),
                items: vec![MeteredItem {
                    tenant: P1,
                    cost: Some(1.0),
                    item: "anthropic/model".into(),
                }],
            })
        }
        async fn spent_periods(
            &self,
            hub: &ClientHub,
            ctx: &SecurityContext,
            org: Uuid,
            periods: &[(OffsetDateTime, OffsetDateTime)],
        ) -> anyhow::Result<Vec<Metered>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            let mut out = Vec::new();
            for &(f, t) in periods {
                out.push(self.spent(hub, ctx, org, f, t).await?);
            }
            Ok(out)
        }
    }

    static COUNTING: Counting = Counting {
        windows: AtomicUsize::new(0),
        reads: AtomicUsize::new(0),
    };
    static COUNTING_METER: CostMeter = CostMeter {
        gear: "test-counting",
        order: 0,
        source: &COUNTING,
    };

    /// A meter that never answers.
    struct Hanging;

    #[async_trait]
    impl MeterSource for Hanging {
        async fn may_view(&self, _: &ClientHub, _: &SecurityContext, _: Uuid) -> bool {
            true
        }
        async fn spent(
            &self,
            _: &ClientHub,
            _: &SecurityContext,
            _: Uuid,
            _: OffsetDateTime,
            _: OffsetDateTime,
        ) -> anyhow::Result<Metered> {
            std::future::pending().await
        }
    }

    static HANGING: Hanging = Hanging;
    static HANGING_METER: CostMeter = CostMeter {
        gear: "test-hanging",
        order: 0,
        source: &HANGING,
    };

    #[tokio::test]
    async fn the_meters_are_asked_once_for_every_window_of_the_board() {
        let span = span(Range::Week, datetime!(2026-10-08 12:00 UTC));
        let read = read_spend(
            async { vec![&COUNTING_METER] },
            &ClientHub::new(),
            &ctx(),
            ORG,
            &span,
            StdDuration::from_secs(5),
        )
        .await;
        let (previous, buckets) = read.expect("shown").expect("read");
        assert_eq!(COUNTING.reads.load(Ordering::SeqCst), 1);
        assert_eq!(COUNTING.windows.load(Ordering::SeqCst), 8);
        assert_eq!(buckets.len(), 7);
        assert_eq!(previous.items.len(), 1);
    }

    #[tokio::test]
    async fn no_meter_the_caller_may_see_through_is_hidden() {
        let span = span(Range::Week, datetime!(2026-10-08 12:00 UTC));
        let read = read_spend(
            async { Vec::new() },
            &ClientHub::new(),
            &ctx(),
            ORG,
            &span,
            StdDuration::from_secs(5),
        )
        .await;
        assert!(read.is_none());
    }

    #[tokio::test]
    async fn a_meter_that_does_not_answer_in_time_is_unread_not_waited_for() {
        let span = span(Range::Quarter, datetime!(2026-10-08 12:00 UTC));
        let started = std::time::Instant::now();
        let read = read_spend(
            async { vec![&HANGING_METER] },
            &ClientHub::new(),
            &ctx(),
            ORG,
            &span,
            StdDuration::from_millis(50),
        )
        .await;
        assert_eq!(read.map(|r| r.err()), Some(Some(Unread::TimedOut)));
        assert!(started.elapsed() < StdDuration::from_secs(5));
    }

    #[tokio::test]
    async fn callers_asking_at_once_wait_for_one_read() {
        let kept: Arc<Kept<u8, u32>> = Arc::new(Kept::new(8));
        let reads = Arc::new(AtomicUsize::new(0));
        let callers = (0..20).map(|_| {
            let kept = Arc::clone(&kept);
            let reads = Arc::clone(&reads);
            tokio::spawn(async move {
                kept.get_or_compute(1, || async {
                    reads.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(StdDuration::from_millis(50)).await;
                    Ok::<_, ()>((7, StdDuration::from_secs(60)))
                })
                .await
            })
        });
        for answer in futures_util::future::join_all(callers).await {
            assert_eq!(answer.unwrap(), Ok(7));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert!(kept.turns.lock().unwrap().is_empty(), "the turn is let go");
    }

    #[tokio::test]
    async fn a_refusal_is_not_kept_and_an_answer_lasts_as_long_as_it_says() {
        let kept: Kept<u8, u32> = Kept::new(8);
        let refused: Result<u32, &str> = kept.get_or_compute(1, || async { Err("no") }).await;
        assert_eq!(refused, Err("no"));
        let first = kept
            .get_or_compute(1, || async { Ok::<_, ()>((1, StdDuration::ZERO)) })
            .await;
        assert_eq!(first, Ok(1));
        // Kept for no time at all: the next caller reads again.
        let second = kept
            .get_or_compute(1, || async { Ok::<_, ()>((2, StdDuration::from_secs(60))) })
            .await;
        assert_eq!(second, Ok(2));
        let third = kept
            .get_or_compute(1, || async { Ok::<_, ()>((3, StdDuration::from_secs(60))) })
            .await;
        assert_eq!(third, Ok(2));
    }
}
