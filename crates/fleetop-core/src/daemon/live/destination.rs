use super::{Readings, Retry};
use crate::{
    model::{Failure, Snapshot},
    transport,
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Destinations {
    checking: HashMap<String, DestinationCheck>,
    fingerprints: HashMap<String, [u8; 32]>,
    parked: HashMap<String, Failure>,
}

pub(super) enum Recheck {
    Obsolete,
    Resume,
    Replace,
}

struct DestinationCheck {
    placeholder: Snapshot,
    resume: async_channel::Receiver<()>,
    // Dropping a check releases its collector, unless the task was replaced.
    _guard: async_channel::Sender<()>,
}

impl DestinationCheck {
    fn new(alias: String) -> Self {
        let (guard, resume) = async_channel::bounded(1);
        Self {
            placeholder: Snapshot {
                alias,
                ..Default::default()
            },
            resume,
            _guard: guard,
        }
    }
}

impl Destinations {
    pub(super) fn checking(&self, alias: &str) -> bool {
        self.checking.contains_key(alias)
    }

    pub(super) fn pending(&self, alias: &str) -> Option<async_channel::Receiver<()>> {
        self.checking.get(alias).map(|check| check.resume.clone())
    }

    pub(super) fn checked_snapshot<'a>(&'a self, host: &'a Snapshot) -> &'a Snapshot {
        self.checking
            .get(&host.alias)
            .map_or(host, |check| &check.placeholder)
    }
}

impl Readings {
    pub(super) fn recheck_destinations(&mut self) {
        self.destinations.checking = self
            .hosts
            .iter()
            .map(|host| &host.alias)
            .chain(self.destinations.parked.keys())
            .map(|alias| (alias.clone(), DestinationCheck::new(alias.clone())))
            .collect();
    }

    pub(super) fn finish_recheck(
        &mut self,
        alias: &str,
        config: Option<&transport::Resolved>,
    ) -> Recheck {
        if self.destinations.checking.remove(alias).is_none() {
            return Recheck::Obsolete;
        }
        if self.resolve_destination(alias, config) {
            Recheck::Replace
        } else {
            Recheck::Resume
        }
    }

    // A changed destination starts a new stream. Failed resolution also invalidates
    // the evidence, but must not reset a failing connection's retry budget.
    pub(super) fn resolve_destination(
        &mut self,
        alias: &str,
        config: Option<&transport::Resolved>,
    ) -> bool {
        let Some(host) = self.hosts.iter_mut().find(|h| h.alias == alias) else {
            return false;
        };
        let failure = if let Some(config) = config {
            let previous = self
                .destinations
                .fingerprints
                .insert(alias.to_owned(), config.fingerprint);
            if previous == Some(config.fingerprint)
                || (previous.is_none() && host.failure.is_none())
            {
                return false;
            }
            self.retries.remove(alias);
            None
        } else {
            host.failure.take()
        };
        self.streams.remove(alias);
        self.confirmations.retain(|(_, target), _| target != alias);
        *host = Snapshot {
            alias: alias.to_owned(),
            destination: self.revision + 1,
            failure,
            ..Default::default()
        };
        host.failure.is_none()
    }

    pub(super) fn reconcile(&mut self) {
        let aliases = &self.sources.aliases;
        self.document
            .settings
            .organization
            .register(aliases.iter().map(String::as_str));
        // Deletion ends the old subscription even if the alias is later re-added.
        for leased in self.leases.values_mut() {
            leased.retain(|alias| aliases.contains(alias));
        }
        let needed = |alias: &String| {
            !self.document.settings.organization.hidden.contains(alias)
                || self.leases.values().any(|leased| leased.contains(alias))
        };
        // Only the connection belongs to a lease. Reopening a hidden alias
        // must observe the same retry deadline and remaining attempts.
        self.destinations
            .parked
            .retain(|alias, _| aliases.contains(alias));
        self.hosts.retain_mut(|h| {
            if !aliases.contains(&h.alias) {
                return false;
            }
            if needed(&h.alias) {
                return true;
            }
            if let Some(failure) = h.failure.take() {
                self.destinations.parked.insert(h.alias.clone(), failure);
            }
            false
        });
        self.destinations.checking.retain(|alias, _| {
            aliases.contains(alias)
                && (needed(alias) || self.destinations.parked.contains_key(alias))
        });
        self.confirmations
            .retain(|(_, alias), _| aliases.contains(alias) && needed(alias));
        self.destinations
            .fingerprints
            .retain(|alias, _| aliases.contains(alias));
        self.streams
            .retain(|alias, _| aliases.contains(alias) && needed(alias));
        self.retries
            .retain(|alias, _| aliases.contains(alias) && needed(alias));
        for alias in aliases.iter().filter(|alias| needed(alias)) {
            if !self.hosts.iter().any(|h| h.alias == *alias) {
                let failure = self.destinations.parked.remove(alias);
                if let Some(failure) = &failure {
                    self.retries
                        .insert(alias.clone(), Retry::new(failure.retry_at));
                }
                self.hosts.push(Snapshot {
                    failure,
                    alias: alias.clone(),
                    destination: self.revision + 1,
                    ..Default::default()
                });
            }
        }
    }
}
