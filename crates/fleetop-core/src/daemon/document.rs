use super::{Alert, AlertTarget};
use crate::settings::Organization;
use serde::{Deserialize, Serialize};
use std::io;

pub(super) type Fields = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Serialize)]
pub(super) struct Document {
    pub alerts: Vec<Alert>,
    #[serde(flatten)]
    pub settings: Settings,
    #[serde(flatten)]
    pub preferences: Fields,
}

impl Document {
    pub(super) fn remove_alert(&mut self, id: &str) -> io::Result<()> {
        let index = self
            .alerts
            .iter()
            .position(|alert| alert.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown alert ID."))?;
        self.alerts.remove(index);
        Ok(())
    }

    pub(super) fn reconcile_alerts(&mut self, previous: Option<&Organization>) {
        let organization = &self.settings.organization;
        let previous = previous.unwrap_or(organization);
        self.alerts.retain_mut(|alert| {
            if alert.triggered.is_some() {
                return true;
            }
            match &mut alert.targets {
                AlertTarget::Fixed(aliases) => {
                    aliases.retain(|alias| !organization.hidden.contains(alias));
                    !aliases.is_empty()
                }
                AlertTarget::Group(name) => {
                    let Some(current) = organization.current_group(previous, name) else {
                        return false;
                    };
                    *name = current.to_owned();
                    true
                }
                AlertTarget::AllVisible => true,
            }
        });
    }

    pub(super) fn merge_preferences(&mut self, preferences: Fields) -> io::Result<()> {
        let shared = serde_json::to_value(&self.settings)?;
        self.preferences.extend(
            preferences
                .into_iter()
                .filter(|(key, _)| key != "alerts" && shared.get(key).is_none()),
        );
        Ok(())
    }

    pub fn open(mut preferences: Fields) -> io::Result<Self> {
        let alerts = preferences
            .remove("alerts")
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let mut settings: Settings =
            serde_json::from_value(serde_json::Value::Object(preferences.clone()))?;
        // Legacy rules had no public ID. Preserve their initial number on the next save.
        for rules in settings.ignored.values_mut() {
            for (index, rule) in rules.iter_mut().enumerate() {
                if rule.id.is_empty() {
                    rule.id = format!("legacy-{}", index + 1);
                }
            }
        }
        let shared = serde_json::to_value(&settings)?;
        preferences.retain(|key, _| shared.get(key).is_none());
        Ok(Self {
            alerts,
            settings,
            preferences,
        })
    }
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub organization: Organization,
    pub ignored: std::collections::HashMap<String, Vec<crate::model::IgnoreRule>>,
    // An older client omits this when committing unrelated settings.
    pub lazy_stream: Option<bool>,
    pub monitoring: Option<Monitoring>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Monitoring {
    #[default]
    Both,
    CpuOnly,
    GpuOnly,
}

impl Monitoring {
    pub(super) fn restrict(self, host: &mut crate::model::Snapshot) {
        if !self.cpu() {
            host.cpu = Default::default();
            host.cpu_percent = None;
            host.cpu_history.clear();
            host.cores = None;
            host.load = None;
            for job in host
                .processes
                .iter_mut()
                .flatten()
                .chain(&mut host.ignored_processes)
            {
                job.cpu_percent = None;
            }
        }
        if !self.gpu() {
            host.gpus.clear();
            host.absent_charts.clear();
            host.diagnostics.clear();
            host.vendor_errors.clear();
            host.processes = None;
            host.ignored_processes.clear();
        }
    }

    pub fn require_gpu(self) -> io::Result<()> {
        if !self.gpu() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "GPU Monitoring is off. Enable it in Settings → General.",
            ));
        }
        Ok(())
    }

    pub fn require_cpu(self) -> io::Result<()> {
        if !self.cpu() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "CPU Monitoring is off. Enable it in Settings → General.",
            ));
        }
        Ok(())
    }

    pub fn cpu(self) -> bool {
        self != Self::GpuOnly
    }

    pub fn gpu(self) -> bool {
        self != Self::CpuOnly
    }
}

impl Settings {
    pub fn monitoring(&self) -> Monitoring {
        self.monitoring.unwrap_or_default()
    }

    pub fn lazy_stream(&self) -> bool {
        self.lazy_stream.unwrap_or(true)
    }

    pub(super) fn unignore(&mut self, alias: &str, id: &str) -> io::Result<()> {
        let rules = self
            .ignored
            .get_mut(alias)
            .ok_or_else(|| io::Error::other("Unknown rule ID."))?;
        let index = rules
            .iter()
            .position(|rule| rule.id == id)
            .ok_or_else(|| io::Error::other("Unknown rule ID."))?;
        rules.remove(index);
        if rules.is_empty() {
            self.ignored.remove(alias);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitoring_defaults_to_both_and_round_trips_single_modes() {
        let mut settings = Settings::default();
        assert_eq!(settings.monitoring(), Monitoring::Both);
        for mode in [Monitoring::CpuOnly, Monitoring::GpuOnly] {
            settings.monitoring = Some(mode);
            let saved = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
            assert_eq!(Document::open(saved).unwrap().settings.monitoring(), mode);
        }
    }

    #[test]
    fn lazy_stream_defaults_on_and_preserves_an_explicit_opt_out() {
        assert!(Settings::default().lazy_stream());
        let mut document = Document::open(Fields::new()).unwrap();
        assert!(document.settings.lazy_stream());
        document.settings.lazy_stream = Some(false);
        let saved = serde_json::from_value(serde_json::to_value(document).unwrap()).unwrap();
        assert!(!Document::open(saved).unwrap().settings.lazy_stream());
    }
}
