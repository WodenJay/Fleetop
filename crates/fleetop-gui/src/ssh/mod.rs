pub mod terminal;

pub fn discover() -> Vec<String> {
    if let Some(root) = crate::UI_SMOKE.get() {
        return fleetop_core::inventory::aliases(Some(root), None);
    }
    fleetop_core::inventory::discover()
}
