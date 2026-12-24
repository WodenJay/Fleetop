use super::Updates;
use crate::update::{self, Prepared, Resume, Verified};
use anyhow::Result;
use gpui_kit::{AppContext, Context};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Manual,
    Background,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Retry,
    Restart,
}

pub struct Attempt {
    tag: String,
    package: Verified,
    request: Restart,
    alerts: Vec<String>,
}

pub struct Staged(Attempt, Result<Prepared>);

impl Attempt {
    pub fn prepare(self) -> Staged {
        let resume = Resume {
            background: self.request == Restart::Background,
            previous_version: Some(env!("CARGO_PKG_VERSION").into()),
            alerts: self.alerts.clone(),
            error: None,
        };
        let prepared = update::prepare(&self.package, &resume);
        Staged(self, prepared)
    }
}

impl Updates {
    fn eligible(&self, request: Restart, settled: bool) -> bool {
        request == Restart::Manual || (settled && self.automatic())
    }

    pub fn begin_install(
        &mut self,
        request: Restart,
        settled: bool,
        alerts: impl FnOnce() -> Vec<String>,
        cx: &mut Context<Self>,
    ) -> Option<Attempt> {
        if self.busy.is_some() || !self.eligible(request, settled) {
            return None;
        }
        let attempt = Attempt {
            tag: self.release.as_ref()?.tag_name.clone(),
            package: self.package.take()?,
            request,
            alerts: alerts(),
        };
        self.error = None;
        self.failure = None;
        self.busy = Some("Installing…".into());
        cx.notify();
        Some(attempt)
    }

    fn decide(
        &self,
        request: Restart,
        settled: bool,
        alerts_changed: bool,
        record: impl FnOnce() -> Result<()>,
    ) -> Result<Outcome> {
        if !self.eligible(request, settled) {
            return Ok(Outcome::Stay);
        }
        // The waiting helper has the old alerts. Only a fresh helper can carry the new ones.
        if alerts_changed {
            return Ok(Outcome::Retry);
        }
        // Without a record, a broken version could install itself over and over.
        let recorded = record();
        if request == Restart::Background {
            recorded?;
        }
        Ok(Outcome::Restart)
    }

    pub fn finish_install(
        &mut self,
        Staged(attempt, prepared): Staged,
        settled: bool,
        alerts: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Outcome {
        let record = || update::remember_attempt(&attempt.tag);
        let result = match prepared {
            Ok(prepared) => {
                match self.decide(attempt.request, settled, alerts != attempt.alerts, record) {
                    Ok(Outcome::Restart) => prepared.commit().map(|()| Outcome::Restart),
                    other => {
                        cx.background_spawn(async move { prepared.cancel() })
                            .detach();
                        other
                    }
                }
            }
            Err(error) => {
                let _ = record();
                Err(error)
            }
        };
        if matches!(result, Ok(Outcome::Restart)) {
            return Outcome::Restart;
        }
        self.busy = None;
        self.package = Some(attempt.package);
        cx.notify();
        result.unwrap_or_else(|error| {
            self.attempted = true;
            self.failure = Some(update::failure_message(
                error,
                "Could not install the update. Try again or install it manually.",
            ));
            Outcome::Stay
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returning_takes_priority_over_retrying_with_new_alerts() {
        let updates = Updates::default();
        let decide =
            |settled| updates.decide(Restart::Background, settled, true, || unreachable!());
        assert_eq!(decide(false).unwrap(), Outcome::Stay);
        assert_eq!(decide(true).unwrap(), Outcome::Retry);
    }

    #[test]
    fn a_failed_release_waits_for_a_manual_retry() {
        let updates = Updates {
            attempted: true,
            ..Updates::default()
        };
        assert_eq!(
            updates
                .decide(Restart::Background, true, false, || unreachable!())
                .unwrap(),
            Outcome::Stay
        );
        assert_eq!(
            updates
                .decide(Restart::Manual, false, false, || Ok(()))
                .unwrap(),
            Outcome::Restart
        );
    }

    #[test]
    fn only_manual_restarts_can_proceed_without_an_attempt_record() {
        let updates = Updates::default();
        let record = || anyhow::bail!("cache is read-only");
        assert!(
            updates
                .decide(Restart::Background, true, false, record)
                .is_err()
        );
        assert_eq!(
            updates
                .decide(Restart::Manual, false, false, record)
                .unwrap(),
            Outcome::Restart
        );
    }
}
