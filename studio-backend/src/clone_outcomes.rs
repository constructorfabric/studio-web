//! How a clone or fetch of a project's source went, and the port its writers
//! record it through (#1071): `studio_kit_ports::clones`, re-exported where
//! it was (ADR-0079). The gear that keeps clone status registers
//! [`CloneOutcomes`] in the `ClientHub`; a writer never names it.

pub use studio_kit_ports::clones::*;

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use toolkit::client_hub::ClientHub;

    use super::*;

    #[derive(Default)]
    struct Kept(Mutex<Vec<(String, Option<CloneCause>)>>);

    #[async_trait]
    impl CloneOutcomes for Kept {
        async fn record(
            &self,
            _: uuid::Uuid,
            clone_url: &str,
            outcome: CloneOutcome,
        ) -> anyhow::Result<()> {
            self.0
                .lock()
                .unwrap()
                .push((clone_url.to_owned(), outcome.failure.map(|f| f.cause)));
            Ok(())
        }

        async fn clear_failure(
            &self,
            _: uuid::Uuid,
            _: &str,
            _: CloneChannel,
            _: i64,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// A writer reaches the store the keeping gear registered, by the port
    /// alone; each outcome is ordered after the one before it.
    #[tokio::test]
    async fn a_writer_records_through_the_registered_port() {
        let hub = ClientHub::new();
        let kept = Arc::new(Kept::default());
        hub.register::<dyn CloneOutcomes>(kept.clone());
        let outcomes = hub.get::<dyn CloneOutcomes>().unwrap();
        let first = CloneOutcome::cloned(CloneChannel::Desktop);
        let failed = CloneOutcome::failed(
            CloneChannel::IdeSession,
            CloneFailure::new(CloneCause::HeldOutside),
        );
        assert!(failed.order > first.order);
        let project = uuid::Uuid::from_u128(0x70);
        outcomes
            .record(project, "https://h/a.git", first)
            .await
            .unwrap();
        outcomes
            .record(project, "https://h/b.git", failed)
            .await
            .unwrap();
        assert_eq!(
            *kept.0.lock().unwrap(),
            [
                ("https://h/a.git".to_owned(), None),
                ("https://h/b.git".to_owned(), Some(CloneCause::HeldOutside)),
            ]
        );
        for cause in CloneCause::ALL {
            assert_eq!(CloneCause::parse(cause.as_str()), Some(cause));
        }
    }
}
