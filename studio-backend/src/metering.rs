//! Cost metering: what Studio meters, in its own words, and the port a use is
//! recorded through (issue #781, ADR-0079 §4 "Cost metering").
//!
//! A [`UsageRecord`] is one model call or one window of an IDE session. It is a
//! **quantity**, never an amount of money: tokens, or seconds of a pod of a
//! given size. What it cost is derived when it is read, from the
//! organization's price list, so changing a price never rewrites history.
//!
//! A gear that meters holds a [`Usage`] handle. Where the records go is a
//! [`UsageRecorder`] the costs kit registers in the `ClientHub`, resolved when
//! a record is made, not when the handle is: Studio gears share one crate, so
//! the toolkit's `deps` cannot order a metering gear after the recorder. An
//! assembly without one records nothing. The core never names the kit.
//!
//! Every key is built from what identifies the use and nothing that changes
//! between two sends: the recorder deduplicates by it, so a record sent again
//! with the same key and the same content is absorbed.

use std::sync::Arc;

use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;

// The vocabulary and the recorder's trait are the metering port's
// (`studio_kit_ports::metering`): the costs kit's crate implements the
// recorder, and the core's metering gears name them from here as before.
pub use studio_kit_ports::metering::{
    Payer, Runtime, SESSION_ITEM, Source, TokenCounts, UsageRecord, UsageRecorder,
};

/// What a metering gear holds to record usage.
#[derive(Clone)]
pub struct Usage(Recorder);

#[derive(Clone)]
enum Recorder {
    /// The [`UsageRecorder`] registered in the hub, looked up per record.
    Hub(Arc<ClientHub>),
    /// A given recorder: what a test reads back.
    #[cfg(test)]
    Fixed(Arc<dyn UsageRecorder>),
}

impl Usage {
    /// The recorder registered in the hub, looked up per record.
    pub fn new(hub: Arc<ClientHub>) -> Self {
        Self(Recorder::Hub(hub))
    }

    /// A given recorder — what a test reads back.
    #[cfg(test)]
    pub fn fixed(recorder: Arc<dyn UsageRecorder>) -> Self {
        Self(Recorder::Fixed(recorder))
    }

    /// Records nothing.
    #[cfg(test)]
    pub fn none() -> Self {
        Self(Recorder::Hub(Arc::new(ClientHub::new())))
    }

    pub async fn record(
        &self,
        ctx: &SecurityContext,
        records: Vec<UsageRecord>,
    ) -> anyhow::Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        match &self.0 {
            Recorder::Hub(hub) => {
                let Ok(recorder) = hub.get::<dyn UsageRecorder>() else {
                    tracing::debug!("no usage recorder in this assembly: usage is not recorded");
                    return Ok(());
                };
                recorder.record(ctx, records).await
            }
            #[cfg(test)]
            Recorder::Fixed(recorder) => recorder.record(ctx, records).await,
        }
    }
}

#[cfg(test)]
#[path = "metering_tests.rs"]
mod tests;
