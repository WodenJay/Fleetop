use super::Palette;
use gpui_kit::{Hsla, component::ThemeColor, rgb};

impl Palette {
    // Project the interpolated RGB values each frame so widgets and custom paint
    // follow the same path, including when switching between light and dark.
    pub(super) fn widgets(self) -> ThemeColor {
        let mut colors = ThemeColor::default();
        macro_rules! paint {
            ($value:expr => $($field:ident),+ ) => {{
                let color = Hsla::from(rgb($value));
                $(colors.$field = color;)+
            }};
        }
        paint!(self.bg => background, table, list, tab_bar, scrollbar);
        paint!(self.title => title_bar, status_bar, sidebar, tab, table_even, list_even);
        paint!(self.panel => group_box, popover, accordion, table_head, table_foot, list_head, tab_active, tab_bar_segmented, description_list_label);
        paint!(self.raised => button, secondary, button_secondary, muted, list_hover, table_hover);
        paint!(self.line => border, input, sidebar_border, window_border, title_bar_border, status_bar_border, table_row_border, chart_grid, skeleton, button_hover, secondary_hover, button_secondary_hover, switch);
        paint!(self.hover => scrollbar_thumb, button_active, secondary_active, button_secondary_active);
        paint!(self.highlight => accent, sidebar_accent, list_active, table_active, drop_target);
        paint!(self.text => foreground, button_foreground, button_secondary_foreground, secondary_foreground, popover_foreground, accent_foreground, sidebar_accent_foreground, group_box_foreground, tab_active_foreground, switch_thumb);
        paint!(self.secondary => sidebar_foreground, description_list_label_foreground, tab_foreground, table_head_foreground, table_foot_foreground);
        paint!(self.muted => muted_foreground, scrollbar_thumb_hover);
        paint!(self.mine => primary, button_primary, sidebar_primary, ring, caret, link, list_highlight_foreground, list_active_border, table_active_border, drag_border, slider_bar, slider_thumb, progress_bar);
        paint!(self.ink => primary_foreground, button_primary_foreground, sidebar_primary_foreground, danger_foreground, button_danger_foreground, info_foreground, button_info_foreground, success_foreground, button_success_foreground, warning_foreground, button_warning_foreground);
        paint!(self.online => success, button_success, chart_bullish);
        paint!(self.error => danger, button_danger, chart_bearish);
        let [cyan, orange, pink, green, blue, purple, red, ..] = self.users;
        paint!(cyan => cyan, cyan_light, chart_1);
        paint!(orange => yellow, yellow_light, chart_2, warning, button_warning);
        paint!(pink => chart_3);
        paint!(green => green, green_light, chart_4);
        paint!(blue => blue, blue_light, chart_5, info, button_info);
        paint!(purple => magenta, magenta_light);
        paint!(red => red, red_light);
        colors.selection = colors.primary.opacity(0.28);
        colors.overlay = Hsla::from(rgb(0)).opacity(0.4);
        macro_rules! states {
            ($base:ident, $hover:ident, $active:ident) => {
                colors.$hover = colors.$base.opacity(0.9);
                colors.$active = colors.$base.opacity(0.8);
            };
        }
        states!(primary, primary_hover, primary_active);
        states!(button_primary, button_primary_hover, button_primary_active);
        states!(link, link_hover, link_active);
        states!(success, success_hover, success_active);
        states!(button_success, button_success_hover, button_success_active);
        states!(danger, danger_hover, danger_active);
        states!(button_danger, button_danger_hover, button_danger_active);
        states!(info, info_hover, info_active);
        states!(button_info, button_info_hover, button_info_active);
        states!(warning, warning_hover, warning_active);
        states!(button_warning, button_warning_hover, button_warning_active);
        colors
    }
}
