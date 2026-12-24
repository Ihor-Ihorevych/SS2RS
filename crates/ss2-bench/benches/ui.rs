//! Building one frame's draw list (`draw_into`), the UI side of the frame (roadmap T10-023b; `docs/UI_BUDGET.md`).

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use ss2_core::settings::Settings;
use ss2_ui::lobby::{Lobby, LobbyConfig};
use ss2_ui::options_panel::OptionsPanel;
use ss2_ui::settings_model::{RowKind, RowSpec, SettingsScreen, TabSpec};
use ss2_ui::{DrawList, Menu};

fn draw(c: &mut Criterion) {
    let mut group = c.benchmark_group("ui");
    let mut list = DrawList::default();

    let menu = Menu::new(Settings::default());
    group.bench_function("draw_into_main_menu", |b| {
        b.iter(|| menu.draw_into(black_box(&mut list)));
    });

    let rows = vec![
        RowSpec::new("vsync", "Vertical sync", RowKind::Toggle, "on"),
        RowSpec::new("shadows", "Shadows", RowKind::Toggle, "on"),
    ];
    let screen = SettingsScreen::new(vec![TabSpec::new("Video", rows)], 15.0).expect("a screen");
    let settings = OptionsPanel::new(screen);
    group.bench_function("draw_into_settings", |b| {
        b.iter(|| settings.draw_into(black_box(&mut list)));
    });

    let lobby = Lobby::new(LobbyConfig::default());
    group.bench_function("draw_into_lobby", |b| {
        b.iter(|| lobby.draw_into(black_box(&mut list)));
    });
    group.finish();
}

criterion_group!(benches, draw);
criterion_main!(benches);
