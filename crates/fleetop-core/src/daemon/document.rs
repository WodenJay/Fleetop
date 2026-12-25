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

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub organization: Organization,
    pub ignored: std::collections::HashMap<String, Vec<crate::model::IgnoreRule>>,
    pub lazy_stream: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            organization: Organization::default(),
            ignored: Default::default(),
            lazy_stream: true,
        }
    }
}

impl Settings {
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
    fn lazy_stream_defaults_on_and_preserves_an_explicit_opt_out() {
        assert!(Settings::default().lazy_stream);
        let mut document = Document::open(Fields::new()).unwrap();
        assert!(document.settings.lazy_stream);
        document.settings.lazy_stream = false;
        let saved = serde_json::from_value(serde_json::to_value(document).unwrap()).unwrap();
        assert!(!Document::open(saved).unwrap().settings.lazy_stream);
    }
}
