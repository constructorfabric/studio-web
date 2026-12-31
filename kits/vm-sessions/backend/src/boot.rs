//! How long a virtual machine may take to come up, from what it boots.
//!
//! A server boots from a volume Cinder makes from the image
//! ([`crate::openstack::root_volume`]). Without the image-volume cache Cinder
//! copies the image whole onto every new volume, so a large guest image takes
//! minutes before the server even starts: on one cloud a 16 GiB raw image
//! needed more than five minutes, where a small cloud image boots in ~25 s.
//! A slow boot is the cloud's pace, not a fault, so neither the readiness
//! probe ([`crate::probe`]) nor a session launch gives up at a fixed five
//! minutes: both wait [`Timing::within`] for the image they boot.

use std::time::Duration;

use serde_json::Value;

/// The wait for a boot from an image of a given size: a base, a minute more
/// for every 2 GiB of the image (what Cinder copies), at most a cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub base: Duration,
    pub per_2_gib: Duration,
    pub cap: Duration,
}

impl Timing {
    /// The real clouds' timing: 5 minutes, a minute per 2 GiB, 30 at most.
    pub const REAL: Timing = Timing {
        base: Duration::from_secs(5 * 60),
        per_2_gib: Duration::from_secs(60),
        cap: Duration::from_secs(30 * 60),
    };

    /// How long a boot from an image of `gib` GiB may take.
    pub fn within(&self, gib: u64) -> Duration {
        let steps = u32::try_from(gib.div_ceil(2)).unwrap_or(u32::MAX);
        self.base
            .saturating_add(self.per_2_gib.saturating_mul(steps))
            .min(self.cap)
    }
}

impl Default for Timing {
    fn default() -> Self {
        Self::REAL
    }
}

/// What Cinder copies for an image, in whole GiB: the larger of its virtual
/// size and its stored size (a qcow2 image is expanded onto the volume).
pub fn image_gib(image: &Value) -> u64 {
    let gib = |v: &Value| v.as_u64().map_or(0, |b| b.div_ceil(1 << 30));
    gib(&image["virtual_size"]).max(gib(&image["size"]))
}

/// Whole minutes, rounded up, as the messages say them.
pub fn minutes(wait: Duration) -> u64 {
    wait.as_secs().div_ceil(60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_wait_grows_a_minute_per_2_gib_up_to_the_cap() {
        let t = Timing::REAL;
        assert_eq!(minutes(t.within(0)), 5);
        // A small cloud image: one step.
        assert_eq!(minutes(t.within(1)), 6);
        assert_eq!(minutes(t.within(2)), 6);
        assert_eq!(minutes(t.within(3)), 7);
        // The 16 GiB guest image: 5 + 8.
        assert_eq!(minutes(t.within(16)), 13);
        assert_eq!(minutes(t.within(50)), 30);
        assert_eq!(minutes(t.within(500)), 30);
        assert_eq!(minutes(t.within(u64::MAX)), 30);
    }

    #[test]
    fn the_image_counts_by_the_larger_of_its_sizes() {
        // A qcow2 image: 600 MiB stored, 3.5 GiB once expanded.
        assert_eq!(
            image_gib(&json!({"size": 600u64 << 20, "virtual_size": 3758096384u64})),
            4
        );
        assert_eq!(image_gib(&json!({"size": 16u64 << 30})), 16);
        assert_eq!(image_gib(&json!({"virtual_size": null})), 0);
    }
}
