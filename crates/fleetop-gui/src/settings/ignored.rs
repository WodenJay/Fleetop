use super::Layout;
pub use crate::model::IgnoreRule;

impl Layout {
    pub fn ignored(&self, alias: &str) -> &[IgnoreRule] {
        self.ignored.get(alias).map_or(&[], Vec::as_slice)
    }

    pub fn set_ignored(&mut self, alias: &str, rule: &IgnoreRule, ignored: bool) {
        let rules = self.ignored.entry(alias.into()).or_default();
        if ignored {
            if !rules.contains(rule) {
                rules.push(rule.clone());
            }
        } else {
            rules.retain(|r| r != rule);
            if rules.is_empty() {
                self.ignored.remove(alias);
            }
        }
    }
}
