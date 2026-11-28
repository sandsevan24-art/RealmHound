//! Drop Alert overlay body.
//!
//! A banner that pops up over the game when a white bag, an ST item or a shiny
//! item drops, then fades out. Unlike Live Combat and Live Loot it is only on
//! screen while an alert is live (or while it is unlocked, so it can be placed):
//! the manager closes the native window the rest of the time.
//!
//! Alerts are recorded for every drop whether or not the overlay is enabled and
//! are judged against the user's toggles at draw time, so changing a toggle
//! applies to the very next frame.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};
use realmhound_core::assets::get_asset_manager;
use realmhound_core::loot::{LootBagType, ProcessedLootDrop};

use crate::rendering::SpriteRenderer;

use super::{HitRegions, OverlayContent};

/// Alerts retained at once. Anything older than the banner lifetime is never
/// drawn, so this only bounds memory while the overlay is switched off.
const MAX_ALERTS: usize = 8;
/// Older alerts shown as one-line entries under the newest one.
const EXTRA_LINES: usize = 2;
/// The banner holds full strength for this long before the fade begins.
const FADE_WINDOW: Duration = Duration::from_millis(1200);

/// What made a drop worth an alert, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AlertKind {
    Shiny,
    St,
    White,
}

impl AlertKind {
    fn label(self) -> &'static str {
        match self {
            Self::Shiny => "SHINY",
            Self::St => "ST",
            Self::White => "WHITE BAG",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Shiny => Color32::from_rgb(255, 214, 64),
            Self::St => Color32::from_rgb(196, 132, 255),
            Self::White => Color32::from_rgb(240, 240, 240),
        }
    }
}

/// Which kinds the user wants alerts for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AlertFilter {
    pub white: bool,
    pub st: bool,
    pub shiny: bool,
}

impl AlertFilter {
    fn allows(&self, kind: AlertKind) -> bool {
        match kind {
            AlertKind::Shiny => self.shiny,
            AlertKind::St => self.st,
            AlertKind::White => self.white,
        }
    }
}

struct Alert {
    at: Instant,
    /// Every reason this drop qualified, best first.
    kinds: Vec<AlertKind>,
    /// The item to name on the banner.
    item: String,
    /// Where it came from, empty when unknown.
    source: String,
}

impl Alert {
    /// The kinds the user has enabled, still best first.
    fn shown_kinds(&self, filter: &AlertFilter) -> Vec<AlertKind> {
        self.kinds
            .iter()
            .copied()
            .filter(|kind| filter.allows(*kind))
            .collect()
    }
}

#[derive(Default)]
pub(super) struct DropAlertOverlay {
    /// Newest first.
    alerts: VecDeque<Alert>,
}

impl DropAlertOverlay {
    /// Record a drop if it is a white bag or holds an ST or shiny item.
    pub(super) fn push(&mut self, drop: &ProcessedLootDrop) {
        let Some(alert) = classify(drop) else {
            return;
        };
        self.alerts.push_front(alert);
        self.alerts.truncate(MAX_ALERTS);
    }

    /// Queue a fake alert so the user can position the window and see the look.
    pub(super) fn push_test(&mut self) {
        self.alerts.push_front(Alert {
            at: Instant::now(),
            kinds: vec![AlertKind::Shiny, AlertKind::St],
            item: "Test Drop".to_string(),
            source: "Drop Alert preview".to_string(),
        });
        self.alerts.truncate(MAX_ALERTS);
    }

    /// Whether at least one alert the user wants is still within its lifetime.
    pub(super) fn is_active(&mut self, filter: &AlertFilter, lifetime: Duration) -> bool {
        self.prune(lifetime);
        self.alerts
            .iter()
            .any(|alert| !alert.shown_kinds(filter).is_empty())
    }

    fn prune(&mut self, lifetime: Duration) {
        self.alerts.retain(|alert| alert.at.elapsed() < lifetime);
    }

    fn body(
        &mut self,
        ui: &mut egui::Ui,
        filter: &AlertFilter,
        lifetime: Duration,
        locked: bool,
    ) {
        self.prune(lifetime);

        let live: Vec<(&Alert, Vec<AlertKind>)> = self
            .alerts
            .iter()
            .map(|alert| (alert, alert.shown_kinds(filter)))
            .filter(|(_, kinds)| !kinds.is_empty())
            .collect();

        let Some((first, rest)) = live.split_first() else {
            // Only reachable while unlocked, when the window is held open so it
            // can be moved into place.
            if !locked {
                ui.label(
                    RichText::new(
                        "Drop alerts appear here. Drag this window where you want them, \
                         then lock it.",
                    )
                    .color(Color32::from_gray(150))
                    .size(12.0),
                );
            }
            return;
        };

        let (newest, newest_kinds) = first;
        let fade = fade_factor(newest.at.elapsed(), lifetime);
        let head = newest_kinds[0];
        let title = newest_kinds
            .iter()
            .map(|kind| kind.label())
            .collect::<Vec<_>>()
            .join(" + ");

        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(format!("\u{2726} {title}"))
                    .size(34.0)
                    .strong()
                    .color(head.color().gamma_multiply(fade)),
            );
            ui.label(
                RichText::new(&newest.item)
                    .size(20.0)
                    .color(Color32::WHITE.gamma_multiply(fade)),
            );
            if !newest.source.is_empty() {
                ui.label(
                    RichText::new(&newest.source)
                        .size(12.0)
                        .color(Color32::from_gray(170).gamma_multiply(fade)),
                );
            }
        });

        for (alert, kinds) in rest.iter().take(EXTRA_LINES) {
            let fade = fade_factor(alert.at.elapsed(), lifetime);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(format!("{} \u{2013} {}", kinds[0].label(), alert.item))
                        .size(13.0)
                        .color(kinds[0].color().gamma_multiply(fade)),
                );
            });
        }
    }
}

/// Full strength until the last [`FADE_WINDOW`] of the lifetime, then a linear
/// fade to nothing.
fn fade_factor(age: Duration, lifetime: Duration) -> f32 {
    let remaining = lifetime.saturating_sub(age);
    if remaining >= FADE_WINDOW {
        1.0
    } else {
        (remaining.as_secs_f32() / FADE_WINDOW.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// Decide whether a drop is alert-worthy and, if so, why and what to call it.
fn classify(drop: &ProcessedLootDrop) -> Option<Alert> {
    let am = get_asset_manager();

    let mut shiny_item: Option<&str> = None;
    let mut st_item: Option<&str> = None;
    for item in &drop.items {
        if shiny_item.is_none() && am.is_shiny(item.item_id) {
            shiny_item = Some(&item.item_name);
        }
        if st_item.is_none()
            && am
                .get_object(item.item_id)
                .map(|object| object.is_st())
                .unwrap_or(false)
        {
            st_item = Some(&item.item_name);
        }
    }
    let white = matches!(
        drop.bag_type,
        LootBagType::White | LootBagType::BoostedWhite
    );

    let mut kinds = Vec::new();
    if shiny_item.is_some() {
        kinds.push(AlertKind::Shiny);
    }
    if st_item.is_some() {
        kinds.push(AlertKind::St);
    }
    if white {
        kinds.push(AlertKind::White);
    }
    if kinds.is_empty() {
        return None;
    }

    // Name the most interesting item: the shiny, else the ST, else whatever is
    // in the white bag.
    let item = shiny_item
        .or(st_item)
        .or_else(|| drop.items.first().map(|item| item.item_name.as_str()))
        .unwrap_or("Unknown item")
        .to_string();

    Some(Alert {
        at: Instant::now(),
        kinds,
        item,
        source: drop.mob_name.clone(),
    })
}

/// Borrows everything one frame of the Drop Alert overlay needs.
pub(super) struct DropAlertContent<'a> {
    pub overlay: &'a mut DropAlertOverlay,
    pub filter: AlertFilter,
    pub lifetime: Duration,
    pub locked: bool,
}

impl OverlayContent for DropAlertContent<'_> {
    fn title_extras(&mut self, _ui: &mut egui::Ui) {}

    fn body(&mut self, ui: &mut egui::Ui, _sprites: &mut SpriteRenderer, _hits: &mut HitRegions) {
        self.overlay
            .body(ui, &self.filter, self.lifetime, self.locked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIFE: Duration = Duration::from_secs(6);

    #[test]
    fn fade_holds_then_ramps_down() {
        assert_eq!(fade_factor(Duration::from_secs(0), LIFE), 1.0);
        assert_eq!(fade_factor(Duration::from_secs(4), LIFE), 1.0);
        let mid = fade_factor(Duration::from_millis(5400), LIFE);
        assert!(mid > 0.0 && mid < 1.0, "mid-fade was {mid}");
        assert_eq!(fade_factor(LIFE, LIFE), 0.0);
        assert_eq!(fade_factor(Duration::from_secs(60), LIFE), 0.0);
    }

    #[test]
    fn filter_decides_which_kinds_show() {
        let alert = Alert {
            at: Instant::now(),
            kinds: vec![AlertKind::Shiny, AlertKind::White],
            item: "x".into(),
            source: String::new(),
        };
        let only_white = AlertFilter {
            white: true,
            st: false,
            shiny: false,
        };
        assert_eq!(alert.shown_kinds(&only_white), vec![AlertKind::White]);
        let none = AlertFilter {
            white: false,
            st: false,
            shiny: false,
        };
        assert!(alert.shown_kinds(&none).is_empty());
    }

    #[test]
    fn test_alert_is_active_then_expires() {
        let all = AlertFilter {
            white: true,
            st: true,
            shiny: true,
        };
        let mut overlay = DropAlertOverlay::default();
        assert!(!overlay.is_active(&all, LIFE));
        overlay.push_test();
        assert!(overlay.is_active(&all, LIFE));
        assert!(!overlay.is_active(&all, Duration::ZERO));
        assert!(overlay.alerts.is_empty());
    }
}
