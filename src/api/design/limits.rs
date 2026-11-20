//! Rate limits and backpressure of the design endpoints.
//!
//! The counters live in the memory of the pod (not in the database): with
//! several pods each pod enforces the limits for the requests it receives. The
//! limits are generous for people and strict for scripts; the quotas of the
//! database (designs, images, bytes) hold across all pods in any case.

use std::{num::NonZeroU32, sync::Arc};

use governor::{
    Quota, RateLimiter,
    clock::{Clock, DefaultClock},
    state::keyed::DefaultKeyedStateStore,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::error::AppError;

type KeyedLimiter = RateLimiter<String, DefaultKeyedStateStore<String>, DefaultClock>;

/// Images that are decoded at the same time per pod (CPU and memory).
const MAX_PARALLEL_IMAGE_JOBS: usize = 2;

#[derive(Clone)]
pub struct DesignLimits {
    project_writes: Arc<KeyedLimiter>,
    project_uploads: Arc<KeyedLimiter>,
    user_writes: Arc<KeyedLimiter>,
    user_uploads: Arc<KeyedLimiter>,
    image_jobs: Arc<Semaphore>,
}

fn per_minute(name: &str, default: u32, factor: u32) -> Arc<KeyedLimiter> {
    let value = std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(default)
        .saturating_mul(factor);
    let quota = Quota::per_minute(NonZeroU32::new(value).unwrap_or(NonZeroU32::MIN));
    Arc::new(RateLimiter::keyed(quota))
}

impl DesignLimits {
    /// Per minute (burst = the same number): 30 writes and 20 uploads per
    /// project, 300 writes and 60 uploads per user. Tunable with
    /// `DESIGN_WRITES_PER_MINUTE_PER_PROJECT`, `..._UPLOADS_...`, `..._PER_USER`.
    pub fn from_env() -> Self {
        // With DISABLE_RATE_LIMIT (tests/dev) the per-user caps are lifted
        // because all tests share a few users. The per-project limits stay.
        let factor = if std::env::var("DISABLE_RATE_LIMIT")
            .is_ok_and(|v| crate::config::switch_value_is_on(&v))
        {
            1000
        } else {
            1
        };
        DesignLimits {
            project_writes: per_minute("DESIGN_WRITES_PER_MINUTE_PER_PROJECT", 30, 1),
            project_uploads: per_minute("DESIGN_UPLOADS_PER_MINUTE_PER_PROJECT", 20, 1),
            user_writes: per_minute("DESIGN_WRITES_PER_MINUTE_PER_USER", 300, factor),
            user_uploads: per_minute("DESIGN_UPLOADS_PER_MINUTE_PER_USER", 60, factor),
            image_jobs: Arc::new(Semaphore::new(MAX_PARALLEL_IMAGE_JOBS)),
        }
    }

    fn check(
        project_limiter: &KeyedLimiter,
        user_limiter: &KeyedLimiter,
        project_id: &Uuid,
        user_id: &str,
    ) -> Result<(), AppError> {
        let clock = DefaultClock::default();
        for (limiter, key) in [
            (project_limiter, project_id.to_string()),
            (user_limiter, user_id.to_string()),
        ] {
            if let Err(not_until) = limiter.check_key(&key) {
                let wait = not_until.wait_time_from(clock.now());
                return Err(AppError::too_many_requests(wait.as_secs().max(1) + 1));
            }
        }
        Ok(())
    }

    /// Counts one write (create, replace, delete, activate, delete image).
    pub fn check_write(&self, project_id: &Uuid, user_id: &str) -> Result<(), AppError> {
        Self::check(&self.project_writes, &self.user_writes, project_id, user_id)
    }

    /// Counts one image upload (repeats of an upload count too).
    pub fn check_upload(&self, project_id: &Uuid, user_id: &str) -> Result<(), AppError> {
        Self::check(
            &self.project_uploads,
            &self.user_uploads,
            project_id,
            user_id,
        )
    }

    /// Bounds the images that are decoded at the same time.
    pub fn image_jobs(&self) -> &Arc<Semaphore> {
        &self.image_jobs
    }

    /// Drops the counters of keys that are fully replenished again, so the
    /// maps do not grow forever.
    pub fn cleanup(&self) {
        for limiter in [
            &self.project_writes,
            &self.project_uploads,
            &self.user_writes,
            &self.user_uploads,
        ] {
            limiter.retain_recent();
            limiter.shrink_to_fit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(writes: u32) -> DesignLimits {
        let quota = |n: u32| {
            Arc::new(RateLimiter::keyed(Quota::per_minute(
                NonZeroU32::new(n).unwrap(),
            )))
        };
        DesignLimits {
            project_writes: quota(writes),
            project_uploads: quota(2),
            user_writes: quota(1000),
            user_uploads: quota(1000),
            image_jobs: Arc::new(Semaphore::new(1)),
        }
    }

    #[test]
    fn the_burst_is_allowed_then_requests_are_refused_with_a_retry_time() {
        let l = limits(3);
        let project = Uuid::new_v4();
        for _ in 0..3 {
            l.check_write(&project, "user").unwrap();
        }
        match l.check_write(&project, "user") {
            Err(AppError::TooManyRequests(secs)) => assert!((1..=61).contains(&secs), "{secs}"),
            other => panic!("expected 429, got {other:?}"),
        }
    }

    #[test]
    fn projects_and_users_are_counted_separately() {
        let l = limits(1);
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        l.check_write(&a, "user").unwrap();
        assert!(l.check_write(&a, "user").is_err());
        l.check_write(&b, "user").unwrap();
        // writes and uploads have their own counters
        l.check_upload(&a, "user").unwrap();
        l.check_upload(&a, "user").unwrap();
        assert!(l.check_upload(&a, "user").is_err());
    }

    #[test]
    fn cleanup_keeps_working() {
        let l = limits(1);
        let p = Uuid::new_v4();
        l.check_write(&p, "u").unwrap();
        l.cleanup();
        assert!(
            l.check_write(&p, "u").is_err(),
            "an exhausted key is not forgotten"
        );
    }
}
