//! The task contract, and the registry that binds a task type to code.
//!
//! Both live in `studio_kit_ports::tasks` (ADR-0079, #1158): a kit's crate
//! registers its handlers there without naming this crate, and the registry
//! is a process-global there for the reasons its module note gives. This
//! module re-exports them where the gear has always named them.

pub use studio_kit_ports::tasks::{
    EndedByQueue, ProgressSink, SyncReporter, TaskContext, TaskHandler, TaskOutcome, handler,
    known_task_types, register,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;

    use super::*;

    struct Stub(&'static str);

    #[async_trait]
    impl TaskHandler for Stub {
        fn task_type(&self) -> &'static str {
            self.0
        }
        async fn run(&self, _ctx: &TaskContext) -> TaskOutcome {
            TaskOutcome::done("stub")
        }
    }

    #[test]
    fn a_registered_type_becomes_resolvable_and_is_listed() {
        // A distinctive name: the registry is process-global, so tests share it.
        register(Arc::new(Stub("test.registered"))).unwrap();
        assert!(handler("test.registered").is_some());
        assert!(known_task_types().contains(&"test.registered"));
    }

    #[test]
    fn a_second_handler_for_one_type_is_refused_not_silently_replaced() {
        register(Arc::new(Stub("test.contested"))).unwrap();
        let err = register(Arc::new(Stub("test.contested")))
            .unwrap_err()
            .to_string();
        assert!(err.contains("already has a handler"), "{err}");
    }

    #[test]
    fn an_unknown_type_resolves_to_nothing_rather_than_a_default() {
        assert!(handler("test.never-registered").is_none());
    }
}
