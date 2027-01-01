//! Look and shared widgets of `camcraft-gui`: colors, fonts, icons, buttons, form rows and the
//! microphone level meter. The colors and sizes are described in `docs/DESIGN.md` §4.

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::ops::RangeInclusive;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, RichText, Role, Sense,
    Stroke, StrokeKind, Vec2, WidgetInfo,
};

/// Background behind the video and the centered screens.
pub const COLOR_STAGE: Color32 = Color32::from_rgb(0x12, 0x12, 0x13);
/// Top bar, status bar and inspector.
pub const COLOR_PANEL: Color32 = Color32::from_rgb(0x23, 0x23, 0x25);
/// Selects, text fields and the level meter.
pub const COLOR_FIELD: Color32 = Color32::from_rgb(0x19, 0x19, 0x1B);
/// Secondary buttons and slider rails.
pub const COLOR_CONTROL: Color32 = Color32::from_rgb(0x38, 0x38, 0x3D);
const COLOR_CONTROL_HOVER: Color32 = Color32::from_rgb(0x45, 0x45, 0x4B);
/// Hairlines between areas.
pub const COLOR_DIVIDER: Color32 = Color32::from_rgb(0x30, 0x30, 0x34);

pub const COLOR_TEXT: Color32 = Color32::from_rgb(0xEC, 0xEC, 0xEE);
pub const COLOR_TEXT_SECONDARY: Color32 = Color32::from_rgb(0xA8, 0xA8, 0xAF);

/// The one accent color: primary buttons, sliders, switches and the selected tab.
pub const COLOR_ACCENT: Color32 = Color32::from_rgb(0x62, 0xBD, 0xF2);
const COLOR_ACCENT_HOVER: Color32 = Color32::from_rgb(0x82, 0xCB, 0xF5);
/// Text and icons on the accent color.
const COLOR_ON_ACCENT: Color32 = Color32::from_rgb(0x0C, 0x1A, 0x24);

pub const COLOR_LIVE: Color32 = Color32::from_rgb(0x3E, 0xCF, 0x8E);
pub const COLOR_WARNING: Color32 = Color32::from_rgb(0xF2, 0xB8, 0x4B);
pub const COLOR_DANGER: Color32 = Color32::from_rgb(0xFF, 0x9D, 0x94);
pub const COLOR_DANGER_SURFACE: Color32 = Color32::from_rgb(0x3A, 0x26, 0x26);

const SEMIBOLD: &str = "semibold";
const CONTROL_HEIGHT: f32 = 32.0;
const SELECT_WIDTH: f32 = 152.0;
const VU_SEGMENT_COUNT: usize = 24;

/// Vector icons painted with [`egui::Painter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioIcon {
    BrandMark,
    Usb,
    Wifi,
    Mic,
    MicOff,
    Rotate,
    Mirror,
    Torch,
    Pause,
    Play,
    Grid,
    Settings,
    Back,
}

/// How much a button stands out. A screen has at most one `Primary` button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    /// Text only, for minor actions.
    Quiet,
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        (
            "inter",
            include_bytes!("../assets/fonts/Inter-Regular.ttf").as_slice(),
        ),
        (
            "inter-semibold",
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf").as_slice(),
        ),
    ] {
        fonts.font_data.insert(
            name.to_owned(),
            Arc::new(egui::FontData::from_static(bytes)),
        );
    }
    // Keep the default fonts behind Inter for characters that it does not have.
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, name) in [
        (FontFamily::Proportional, "inter"),
        (FontFamily::Name(SEMIBOLD.into()), "inter-semibold"),
    ] {
        let mut list = vec![name.to_owned()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
}

/// Sets the fonts, colors and spacing of the whole app.
pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        use egui::TextStyle;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, semibold(24.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.interact_size = Vec2::new(32.0, 28.0);
        style.spacing.slider_rail_height = 4.0;

        let mut visuals = egui::Visuals::dark();
        visuals.weak_text_color = Some(COLOR_TEXT_SECONDARY);
        visuals.panel_fill = COLOR_STAGE;
        visuals.window_fill = COLOR_PANEL;
        visuals.window_stroke = Stroke::new(1.0, COLOR_CONTROL);
        visuals.window_corner_radius = CornerRadius::same(10);
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.extreme_bg_color = COLOR_FIELD;
        visuals.text_edit_bg_color = Some(COLOR_FIELD);
        visuals.faint_bg_color = COLOR_PANEL;
        visuals.warn_fg_color = COLOR_WARNING;
        visuals.error_fg_color = COLOR_DANGER;
        visuals.hyperlink_color = COLOR_ACCENT;
        visuals.slider_trailing_fill = true;
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        visuals.selection = egui::style::Selection {
            bg_fill: COLOR_ACCENT,
            stroke: Stroke::new(1.0, COLOR_ON_ACCENT),
        };

        let widgets = &mut visuals.widgets;
        for (state, fill, border, text) in [
            (
                &mut widgets.noninteractive,
                COLOR_PANEL,
                Stroke::new(1.0, COLOR_DIVIDER),
                COLOR_TEXT,
            ),
            (
                &mut widgets.inactive,
                COLOR_CONTROL,
                Stroke::NONE,
                COLOR_TEXT,
            ),
            (
                &mut widgets.hovered,
                COLOR_CONTROL_HOVER,
                Stroke::NONE,
                COLOR_TEXT,
            ),
            // egui also draws the widget that has keyboard focus in this state.
            (
                &mut widgets.active,
                COLOR_CONTROL_HOVER,
                Stroke::new(1.5, COLOR_TEXT),
                COLOR_TEXT,
            ),
            (
                &mut widgets.open,
                COLOR_CONTROL_HOVER,
                Stroke::NONE,
                COLOR_TEXT,
            ),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = border;
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(6);
            state.expansion = 0.0;
        }
        style.visuals = visuals;
    });
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Semibold text for names, section titles and buttons.
pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(semibold(size)).color(COLOR_TEXT)
}

/// Shows the title of a screen with one explaining line below it.
pub fn screen_title(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.label(strong(title, 24.0));
    ui.label(RichText::new(hint).color(COLOR_TEXT_SECONDARY));
}

/// Shows the title of a group of settings.
pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(strong(title, 13.0));
}

/// Shows small explaining text that wraps.
pub fn caption(ui: &mut egui::Ui, text: &str, color: Color32) -> Response {
    ui.label(RichText::new(text).color(color).small())
}

/// Draws a dot that marks a live connection.
pub fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

/// Shows a text button.
pub fn button(ui: &mut egui::Ui, label: &str, kind: ButtonKind) -> Response {
    let (fill, hover, text) = match kind {
        ButtonKind::Primary => (COLOR_ACCENT, COLOR_ACCENT_HOVER, COLOR_ON_ACCENT),
        ButtonKind::Secondary => (COLOR_CONTROL, COLOR_CONTROL_HOVER, COLOR_TEXT),
        ButtonKind::Quiet => (Color32::TRANSPARENT, COLOR_CONTROL, COLOR_ACCENT),
    };
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = hover;
        widgets.active.weak_bg_fill = hover;
        let padding = if kind == ButtonKind::Quiet { 8.0 } else { 16.0 };
        ui.spacing_mut().button_padding.x = padding;
        ui.add(
            egui::Button::new(strong(label, 13.0).color(text))
                .min_size(Vec2::new(0.0, CONTROL_HEIGHT)),
        )
    })
    .inner
}

/// Shows a square button with only an icon. `label` is its tooltip and its accessible name.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: StudioIcon,
    label: &str,
    selected: Option<bool>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 36.0), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| match selected {
        Some(on) => WidgetInfo::selected(Role::Button, enabled, on, label),
        None => WidgetInfo::labeled(Role::Button, enabled, label),
    });

    let on = selected == Some(true);
    let color = if !enabled {
        COLOR_TEXT_SECONDARY.gamma_multiply(0.5)
    } else if on {
        COLOR_ACCENT
    } else {
        COLOR_TEXT
    };
    if enabled && (on || resp.hovered()) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), COLOR_CONTROL);
    }
    paint_focus(ui, &resp, rect, 6);
    paint_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
        icon,
        color,
    );
    resp.on_hover_text(label).on_disabled_hover_text(label)
}

fn paint_focus(ui: &egui::Ui, resp: &Response, rect: Rect, radius: u8) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(radius),
            Stroke::new(1.5, COLOR_TEXT),
            StrokeKind::Outside,
        );
    }
}

/// Lays out one setting: its name on the left and its control on the right.
pub fn control_row(
    ui: &mut egui::Ui,
    label: &str,
    add_control: impl FnOnce(&mut egui::Ui) -> Response,
) -> Response {
    ui.horizontal(|ui| {
        ui.set_min_height(CONTROL_HEIGHT);
        let name = ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            add_control(ui).labelled_by(name.id)
        })
        .inner
    })
    .inner
}

/// Shows a setting with an on/off switch. Returns true when the user changed it.
pub fn toggle_row(ui: &mut egui::Ui, label: &str, on: &mut bool) -> bool {
    control_row(ui, label, |ui| toggle(ui, label, on)).changed()
}

fn toggle(ui: &mut egui::Ui, label: &str, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(32.0, 18.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, *on, label));

    let (track, knob) = if *on {
        (COLOR_ACCENT, COLOR_ON_ACCENT)
    } else {
        (COLOR_CONTROL_HOVER, COLOR_TEXT_SECONDARY)
    };
    let x = if *on {
        rect.right() - 9.0
    } else {
        rect.left() + 9.0
    };
    ui.painter().rect_filled(rect, CornerRadius::same(9), track);
    ui.painter()
        .circle_filled(Pos2::new(x, rect.center().y), 6.0, knob);
    paint_focus(ui, &resp, rect.expand(2.0), 11);
    resp
}

/// Shows a setting with a drop-down list. Returns true when the user picked another value.
pub fn select_row<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    label: &str,
    selected_text: &str,
    value: &mut T,
    options: &[(T, String)],
) -> bool {
    let mut changed = false;
    control_row(ui, label, |ui| {
        ui.scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = COLOR_FIELD;
            widgets.hovered.weak_bg_fill = COLOR_CONTROL;
            widgets.active.weak_bg_fill = COLOR_CONTROL;
            widgets.open.weak_bg_fill = COLOR_CONTROL;
            egui::ComboBox::from_id_salt(label)
                .width(SELECT_WIDTH)
                .truncate()
                .icon(|ui, rect, visuals, _is_open| {
                    let c = rect.center();
                    ui.painter().line(
                        vec![
                            c + Vec2::new(-4.0, -2.0),
                            c + Vec2::new(0.0, 2.0),
                            c + Vec2::new(4.0, -2.0),
                        ],
                        Stroke::new(1.5, visuals.fg_stroke.color),
                    );
                })
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for (option, text) in options {
                        changed |= ui
                            .selectable_value(value, option.clone(), text.as_str())
                            .changed();
                    }
                })
                .response
        })
        .inner
    });
    changed
}

/// How [`slider_row`] shows its value.
pub struct SliderFormat {
    pub suffix: &'static str,
    pub decimals: usize,
    pub step: f64,
}

/// Shows a setting with a slider. The value on the right can be clicked to type a number.
pub fn slider_row<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut N,
    range: RangeInclusive<N>,
    format: &SliderFormat,
) -> bool {
    let typed = control_row(ui, label, |ui| {
        ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.spacing_mut().button_padding.x = 6.0;
            ui.add(
                egui::DragValue::new(value)
                    .range(range.clone())
                    .speed(0.0)
                    .suffix(format.suffix)
                    .fixed_decimals(format.decimals)
                    .update_while_editing(false),
            )
        })
        .inner
        .on_hover_text("Click to type a value")
    });

    let slid = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.spacing_mut().interact_size.y = 18.0;
            ui.spacing_mut().slider_width = ui.available_width();
            let resp = ui.add(
                egui::Slider::new(value, range.clone())
                    .step_by(format.step)
                    .show_value(false),
            );
            // egui rounds to the step after it limits the value, which can pass the end.
            if *value > *range.end() {
                *value = *range.end();
            }
            let enabled = ui.is_enabled();
            resp.widget_info(|| WidgetInfo::slider(enabled, value.to_f64(), label));

            // egui paints the handle in the color of the rail, so put a lighter one on top.
            let (min, max) = (range.start().to_f64(), range.end().to_f64());
            let t = if max > min {
                ((value.to_f64() - min) / (max - min)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let radius = resp.rect.height() / 2.5;
            let x = egui::lerp(resp.rect.left() + radius..=resp.rect.right() - radius, t);
            let center = Pos2::new(x, resp.rect.center().y);
            let color = if enabled {
                COLOR_TEXT
            } else {
                COLOR_CONTROL_HOVER
            };
            ui.painter().circle_filled(center, radius, color);
            if resp.has_focus() {
                ui.painter()
                    .circle_stroke(center, radius + 2.0, Stroke::new(1.5, COLOR_ACCENT));
            }
            resp
        })
        .inner;
    typed.changed() || slid.changed()
}

/// Shows tabs with a line below the selected one.
pub fn tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, current: &mut T, options: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        for &(value, label) in options {
            let selected = *current == value;
            let color = if selected {
                COLOR_TEXT
            } else {
                COLOR_TEXT_SECONDARY
            };
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_owned(), semibold(13.0), color);
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::new(galley.size().x, 40.0), Sense::click());
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
            let pos = rect.center() - galley.size() * 0.5;
            let color = if resp.hovered() { COLOR_TEXT } else { color };
            ui.painter()
                .galley_with_override_text_color(pos, galley, color);
            if selected {
                let line = Rect::from_min_max(
                    Pos2::new(rect.left(), rect.bottom() - 2.0),
                    rect.right_bottom(),
                );
                ui.painter().rect_filled(line, 0.0, COLOR_ACCENT);
            }
            paint_focus(ui, &resp, rect.shrink2(Vec2::new(-4.0, 6.0)), 6);
            if resp.clicked() {
                *current = value;
            }
        }
    });
}

/// Shows `add_contents` in a column of at most `width`, centered on the screen. Scrolls when the
/// window is too small.
pub fn centered_column(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    center_vertically: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let avail = ui.available_size();
    // The height is only known after drawing, so use the one from the previous frame.
    let height_id = ui.scope_id().with(id_salt).with("height");
    let last_height = ui.ctx().data(|d| d.get_temp::<f32>(height_id));
    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let top = match last_height {
                Some(height) if center_vertically => ((avail.y - height) * 0.5).max(24.0),
                _ => 32.0,
            };
            ui.add_space(top);
            let width = width.min(avail.x - 48.0);
            let origin = Pos2::new(
                ui.max_rect().left() + (avail.x - width) * 0.5,
                ui.cursor().top(),
            );
            let column = Rect::from_min_size(origin, Vec2::new(width, avail.y));
            let height = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(column)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                    add_contents,
                )
                .response
                .rect
                .height();
            ui.add_space(24.0);
            if last_height.is_none_or(|last| (last - height).abs() > 0.5) {
                ui.ctx().data_mut(|d| d.insert_temp(height_id, height));
                ui.ctx().request_repaint();
            }
        });
}

/// Latency target from `docs/PRD.md`, not counting the camera itself.
#[must_use]
pub const fn latency_target_ms(wifi: bool) -> f64 {
    if wifi { 60.0 } else { 35.0 }
}

/// Maps latency added after the camera (ms) to green within the target, amber up to twice the
/// target, and red beyond.
#[must_use]
pub fn added_latency_color(added_ms: f64, target_ms: f64) -> Color32 {
    if added_ms <= target_ms {
        COLOR_LIVE
    } else if added_ms <= target_ms * 2.0 {
        COLOR_WARNING
    } else {
        COLOR_DANGER
    }
}

/// Allocates and paints a standalone vector icon.
pub fn icon_widget(ui: &mut egui::Ui, size: f32, icon: StudioIcon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
}

/// Draws a crisp vector icon inside `rect` using [`egui::Painter`].
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: StudioIcon, color: Color32) {
    let side = rect.width().min(rect.height());
    let c = rect.center();
    let r = side * 0.42;
    let sw = (side * 0.08).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    match icon {
        StudioIcon::BrandMark => {
            paint_brand_mark(painter, rect);
        }
        StudioIcon::Usb => {
            // Vertical trunk + circle base + fork branches
            let top = Pos2::new(c.x, c.y - r * 0.9);
            let bot = Pos2::new(c.x, c.y + r * 0.65);
            painter.line_segment([top, bot], stroke);
            painter.circle_filled(Pos2::new(c.x, c.y + r * 0.78), sw * 1.15, color);
            // Arrow tip at top
            painter.line_segment([top, Pos2::new(c.x - r * 0.28, top.y + r * 0.32)], stroke);
            painter.line_segment([top, Pos2::new(c.x + r * 0.28, top.y + r * 0.32)], stroke);
            // Left square branch
            let left_elbow = Pos2::new(c.x - r * 0.55, c.y - r * 0.05);
            painter.line_segment([Pos2::new(c.x, c.y + r * 0.32), left_elbow], stroke);
            painter.line_segment(
                [left_elbow, Pos2::new(left_elbow.x, c.y - r * 0.42)],
                stroke,
            );
            painter.rect_filled(
                Rect::from_center_size(
                    Pos2::new(left_elbow.x, c.y - r * 0.48),
                    Vec2::splat(sw * 1.9),
                ),
                1.0,
                color,
            );
            // Right circle branch
            let right_elbow = Pos2::new(c.x + r * 0.55, c.y - r * 0.15);
            painter.line_segment([Pos2::new(c.x, c.y + r * 0.18), right_elbow], stroke);
            painter.circle_filled(Pos2::new(right_elbow.x, c.y - r * 0.36), sw * 1.0, color);
        }
        StudioIcon::Wifi => {
            let origin = Pos2::new(c.x, c.y + r * 0.65);
            painter.circle_filled(origin, sw * 1.05, color);
            for scale in [0.55_f32, 0.95_f32, 1.35_f32] {
                paint_arc(
                    painter,
                    origin,
                    r * scale,
                    -FRAC_PI_2 - 0.72,
                    -FRAC_PI_2 + 0.72,
                    stroke,
                    10,
                );
            }
        }
        StudioIcon::Mic => {
            let cap = Rect::from_center_size(
                Pos2::new(c.x, c.y - r * 0.22),
                Vec2::new(r * 0.74, r * 1.1),
            );
            painter.rect_stroke(cap, CornerRadius::same(4), stroke, StrokeKind::Inside);
            paint_arc(
                painter,
                Pos2::new(c.x, c.y - r * 0.05),
                r * 0.66,
                0.0,
                PI,
                stroke,
                12,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x, c.y + r * 0.61),
                    Pos2::new(c.x, c.y + r * 0.92),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.42, c.y + r * 0.92),
                    Pos2::new(c.x + r * 0.42, c.y + r * 0.92),
                ],
                stroke,
            );
        }
        StudioIcon::MicOff => {
            paint_icon(painter, rect, StudioIcon::Mic, color.gamma_multiply(0.75));
            painter.line_segment(
                [
                    Pos2::new(c.x - r * 0.85, c.y - r * 0.85),
                    Pos2::new(c.x + r * 0.85, c.y + r * 0.85),
                ],
                Stroke::new(sw * 1.15, color),
            );
        }
        StudioIcon::Rotate => {
            // Clockwise arrow around most of a circle
            let rad = r * 0.82;
            let end = TAU - 0.5;
            paint_arc(painter, c, rad, 0.35, end, stroke, 24);
            let tip = c + rad * Vec2::angled(end);
            painter.line(
                vec![
                    Pos2::new(tip.x, tip.y - r * 0.55),
                    tip,
                    Pos2::new(tip.x - r * 0.55, tip.y),
                ],
                stroke,
            );
        }
        StudioIcon::Mirror => {
            // Dashed center axis + left filled triangle + right outlined triangle
            painter.line_segment(
                [Pos2::new(c.x, c.y - r * 0.9), Pos2::new(c.x, c.y + r * 0.9)],
                stroke,
            );
            let left_tri = vec![
                Pos2::new(c.x - r * 0.25, c.y - r * 0.62),
                Pos2::new(c.x - r * 0.85, c.y + r * 0.56),
                Pos2::new(c.x - r * 0.25, c.y + r * 0.56),
            ];
            painter.add(egui::Shape::convex_polygon(left_tri, color, Stroke::NONE));

            let p1 = Pos2::new(c.x + r * 0.25, c.y - r * 0.62);
            let p2 = Pos2::new(c.x + r * 0.85, c.y + r * 0.56);
            let p3 = Pos2::new(c.x + r * 0.25, c.y + r * 0.56);
            painter.line(vec![p1, p2, p3, p1], stroke);
        }
        StudioIcon::Torch => {
            // Sun / flashlight bulb rays
            painter.circle_stroke(c, r * 0.36, stroke);
            for i in 0..8 {
                let ang = (i as f32) * (TAU / 8.0);
                let inner = Pos2::new(c.x + ang.cos() * r * 0.58, c.y + ang.sin() * r * 0.58);
                let outer = Pos2::new(c.x + ang.cos() * r * 0.88, c.y + ang.sin() * r * 0.88);
                painter.line_segment([inner, outer], stroke);
            }
        }
        StudioIcon::Pause => {
            let bar_w = (r * 0.42).max(2.0);
            let bar_h = r * 1.45;
            let left =
                Rect::from_center_size(Pos2::new(c.x - r * 0.42, c.y), Vec2::new(bar_w, bar_h));
            let right =
                Rect::from_center_size(Pos2::new(c.x + r * 0.42, c.y), Vec2::new(bar_w, bar_h));
            painter.rect_filled(left, CornerRadius::same(1), color);
            painter.rect_filled(right, CornerRadius::same(1), color);
        }
        StudioIcon::Play => {
            let tri = vec![
                Pos2::new(c.x - r * 0.48, c.y - r * 0.72),
                Pos2::new(c.x + r * 0.72, c.y),
                Pos2::new(c.x - r * 0.48, c.y + r * 0.72),
            ];
            painter.add(egui::Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        StudioIcon::Settings => {
            // Two sliders
            for (y, knob) in [(-0.42, 0.3), (0.42, -0.3)] {
                let y = c.y + r * y;
                let knob = Pos2::new(c.x + r * knob, y);
                let gap = r * 0.28;
                painter.line_segment([Pos2::new(c.x - r, y), knob - Vec2::new(gap, 0.0)], stroke);
                painter.line_segment([knob + Vec2::new(gap, 0.0), Pos2::new(c.x + r, y)], stroke);
                painter.circle_stroke(knob, gap, stroke);
            }
        }
        StudioIcon::Back => {
            painter.line(
                vec![
                    Pos2::new(c.x + r * 0.3, c.y - r * 0.7),
                    Pos2::new(c.x - r * 0.4, c.y),
                    Pos2::new(c.x + r * 0.3, c.y + r * 0.7),
                ],
                stroke,
            );
        }
        StudioIcon::Grid => {
            let box_rect = Rect::from_center_size(c, Vec2::splat(r * 1.7));
            painter.rect_stroke(box_rect, CornerRadius::same(2), stroke, StrokeKind::Inside);
            let third_x1 = box_rect.min.x + box_rect.width() / 3.0;
            let third_x2 = box_rect.min.x + box_rect.width() * 2.0 / 3.0;
            let third_y1 = box_rect.min.y + box_rect.height() / 3.0;
            let third_y2 = box_rect.min.y + box_rect.height() * 2.0 / 3.0;
            painter.line_segment(
                [
                    Pos2::new(third_x1, box_rect.min.y),
                    Pos2::new(third_x1, box_rect.max.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(third_x2, box_rect.min.y),
                    Pos2::new(third_x2, box_rect.max.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(box_rect.min.x, third_y1),
                    Pos2::new(box_rect.max.x, third_y1),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(box_rect.min.x, third_y2),
                    Pos2::new(box_rect.max.x, third_y2),
                ],
                stroke,
            );
        }
    }
}

/// Paints the CamCraft tarsier inside `rect`. With few pixels it shows only the face, because the
/// fur of the whole animal would blur.
fn paint_brand_mark(painter: &egui::Painter, rect: Rect) {
    const MIN_WHOLE_PIXELS: f32 = 48.0;
    const WHOLE: &[u8; 192 * 192 * 4] = include_bytes!("../assets/logo-192.rgba");
    const FACE: &[u8; 72 * 72 * 4] = include_bytes!("../assets/logo-face-72.rgba");

    let ctx = painter.ctx();
    let pixels = rect.width().min(rect.height()) * ctx.pixels_per_point();
    let (name, side, rgba) = if pixels >= MIN_WHOLE_PIXELS {
        ("camcraft_logo", 192, WHOLE.as_slice())
    } else {
        ("camcraft_logo_face", 72, FACE.as_slice())
    };
    let id = egui::Id::unique(name);
    let cached = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let image = egui::ColorImage::from_rgba_unmultiplied([side, side], rgba);
        let options =
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let texture = ctx.load_texture(name, image, options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });

    let side = rect.width().min(rect.height());
    painter.image(
        texture.id(),
        Rect::from_center_size(rect.center(), Vec2::splat(side)),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_rad: f32,
    end_rad: f32,
    stroke: Stroke,
    steps: usize,
) {
    let steps = steps.max(4);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let ang = start_rad + (end_rad - start_rad) * t;
        pts.push(Pos2::new(
            center.x + radius * ang.cos(),
            center.y + radius * ang.sin(),
        ));
    }
    painter.line(pts, stroke);
}

/// Renders a 24-segment LED dBFS VU meter (`-60` to `0 dB`) with peak hold and clipping highlight.
pub fn render_led_vu_meter(
    ui: &mut egui::Ui,
    level_norm: f32,
    peak_norm: f32,
    rms_db: f32,
    active: bool,
    muted: bool,
    clipping: bool,
) {
    let level = if active && !muted {
        level_norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let peak = if active && !muted {
        peak_norm.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (db_text, db_color) = if !active {
        ("Off".to_owned(), COLOR_TEXT_SECONDARY)
    } else if muted {
        ("Muted".to_owned(), COLOR_DANGER)
    } else if clipping {
        (format!("{rms_db:.0} dB, too loud"), COLOR_DANGER)
    } else {
        (format!("{rms_db:.0} dB"), COLOR_TEXT)
    };

    ui.horizontal(|ui| {
        ui.label("Level");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(db_text).color(db_color));
        });
    });

    let avail_w = ui.available_width().max(80.0);
    let (well_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 18.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(
        well_rect,
        CornerRadius::same(4),
        COLOR_FIELD,
        Stroke::new(1.0, COLOR_DIVIDER),
        StrokeKind::Inside,
    );

    let inner = well_rect.shrink(3.0);
    let gap = 2.0;
    let total_gap = gap * (VU_SEGMENT_COUNT - 1) as f32;
    let seg_w = ((inner.width() - total_gap) / VU_SEGMENT_COUNT as f32).max(2.0);
    let lit_count = lit_led_count(level, VU_SEGMENT_COUNT);
    let peak_idx = peak_led_index(peak, VU_SEGMENT_COUNT);

    for idx in 0..VU_SEGMENT_COUNT {
        let x0 = inner.min.x + idx as f32 * (seg_w + gap);
        let seg_rect =
            Rect::from_min_size(Pos2::new(x0, inner.min.y), Vec2::new(seg_w, inner.height()));
        let frac = (idx + 1) as f32 / VU_SEGMENT_COUNT as f32;
        let base_color = led_zone_color(frac);

        let is_lit = idx < lit_count;
        let is_peak = peak_idx == Some(idx);
        let is_clip_led = clipping && active && !muted && idx + 1 == VU_SEGMENT_COUNT;

        let fill = if is_clip_led {
            COLOR_DANGER
        } else if is_lit || is_peak {
            base_color
        } else {
            base_color.gamma_multiply(0.16)
        };

        painter.rect_filled(seg_rect, CornerRadius::same(2), fill);
        if is_peak || is_clip_led {
            painter.rect_stroke(
                seg_rect,
                CornerRadius::same(2),
                Stroke::new(1.0, COLOR_TEXT.gamma_multiply(0.8)),
                StrokeKind::Inside,
            );
        }
    }

    let (scale_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 16.0), egui::Sense::hover());
    let font = FontId::proportional(11.0);
    for (frac, align, label) in [
        (0.0_f32, egui::Align2::LEFT_TOP, "-60"),
        (0.40_f32, egui::Align2::CENTER_TOP, "-36"),
        (0.70_f32, egui::Align2::CENTER_TOP, "-18"),
        (1.0_f32, egui::Align2::RIGHT_TOP, "0 dB"),
    ] {
        let x = scale_rect.min.x + scale_rect.width() * frac;
        ui.painter().text(
            Pos2::new(x, scale_rect.min.y + 1.0),
            align,
            label,
            font.clone(),
            COLOR_TEXT_SECONDARY,
        );
    }
}

#[must_use]
fn led_zone_color(frac: f32) -> Color32 {
    if frac > 0.90 {
        COLOR_DANGER
    } else if frac > 0.70 {
        COLOR_WARNING
    } else {
        COLOR_LIVE
    }
}

#[must_use]
fn lit_led_count(level_norm: f32, total_leds: usize) -> usize {
    if level_norm <= 0.005 {
        return 0;
    }
    ((level_norm.clamp(0.0, 1.0) * total_leds as f32).ceil() as usize).min(total_leds)
}

#[must_use]
fn peak_led_index(peak_norm: f32, total_leds: usize) -> Option<usize> {
    if peak_norm <= 0.01 || total_leds == 0 {
        return None;
    }
    let idx = ((peak_norm.clamp(0.0, 1.0) * total_leds as f32).ceil() as usize)
        .saturating_sub(1)
        .min(total_leds - 1);
    Some(idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_keeps_a_maximum_that_is_not_on_a_step() {
        let format = SliderFormat {
            suffix: "×",
            decimals: 1,
            step: 0.1,
        };
        let ctx = egui::Context::default();
        let mut zoom = 4.56_f32;
        for _ in 0..3 {
            let mut changed = false;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                changed |= slider_row(ui, "Zoom", &mut zoom, 1.0..=4.56, &format);
            });
            // Nothing is drawn, so the font texture is not needed.
            output.textures_delta.clear();
            assert_eq!(zoom, 4.56);
            assert!(!changed, "an untouched slider must not send a command");
        }
    }

    fn relative_luminance(c: Color32) -> f64 {
        fn channel(v: u8) -> f64 {
            let s = f64::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast_ratio(fg: Color32, bg: Color32) -> f64 {
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn text_tokens_satisfy_wcag_aa_contrast() {
        for bg in [COLOR_STAGE, COLOR_PANEL, COLOR_FIELD, COLOR_CONTROL] {
            for fg in [
                COLOR_TEXT,
                COLOR_TEXT_SECONDARY,
                COLOR_ACCENT,
                COLOR_LIVE,
                COLOR_WARNING,
                COLOR_DANGER,
            ] {
                assert!(contrast_ratio(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
            }
        }
        for bg in [COLOR_ACCENT, COLOR_ACCENT_HOVER] {
            assert!(contrast_ratio(COLOR_ON_ACCENT, bg) >= 4.5);
        }
        assert!(contrast_ratio(COLOR_TEXT, COLOR_DANGER_SURFACE) >= 4.5);
    }

    #[test]
    fn vu_meter_led_mapping_is_bounded() {
        assert_eq!(lit_led_count(0.0, 24), 0);
        assert_eq!(lit_led_count(0.5, 24), 12);
        assert_eq!(lit_led_count(1.0, 24), 24);
        assert_eq!(peak_led_index(0.0, 24), None);
        assert_eq!(peak_led_index(1.0, 24), Some(23));
        assert_eq!(led_zone_color(0.5), COLOR_LIVE);
        assert_eq!(led_zone_color(0.8), COLOR_WARNING);
        assert_eq!(led_zone_color(0.95), COLOR_DANGER);
    }

    #[test]
    fn added_latency_color_uses_the_target_of_the_connection() {
        assert_eq!(
            added_latency_color(35.0, latency_target_ms(false)),
            COLOR_LIVE
        );
        assert_eq!(
            added_latency_color(50.0, latency_target_ms(false)),
            COLOR_WARNING
        );
        assert_eq!(
            added_latency_color(50.0, latency_target_ms(true)),
            COLOR_LIVE
        );
        assert_eq!(
            added_latency_color(71.0, latency_target_ms(false)),
            COLOR_DANGER
        );
        assert_eq!(
            added_latency_color(121.0, latency_target_ms(true)),
            COLOR_DANGER
        );
    }
}
