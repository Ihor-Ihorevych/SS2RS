//! The rules a host sets before a co-op game starts (T10-151): the Game page's own (`GameSettings::rules`), on the two
//! pages of the multiplayer screens that the original has for them.

use ss2_game::settings::RulesSettings;
use ss2_ui::coop_menu::CoopRule;

/// The rules as the pages offer them.
pub(crate) fn offered(r: &RulesSettings) -> Vec<CoopRule> {
    let yes_no = |label, items, on: bool| CoopRule {
        label,
        items,
        value: on.into(),
        range: None,
    };
    let number = |label, value: i64, (least, most, unit): (u8, u8, u8)| CoopRule {
        label,
        items: false,
        value: u8::try_from(value / i64::from(unit))
            .unwrap_or(if value < 0 { 0 } else { u8::MAX })
            .clamp(least, most),
        range: Some((least, most, unit)),
    };
    let enemies = i64::from(r.enemy_multiplier_per_player);
    let strength = i64::from(r.enemy_strength_per_player);
    vec![
        yes_no("USE LIVES", false, r.use_lives),
        number("LIVES", r.max_lives.into(), (1, 99, 1)),
        yes_no("FRIENDLY FIRE", false, r.friendly_fire),
        yes_no("RESPAWN IN PLACE", false, r.respawn_in_place),
        yes_no("ROCKET JUMPING", false, r.rocket_jumping),
        yes_no("INFINITE AMMO", false, r.infinite_ammo),
        number("ENEMIES PER PLAYER %", enemies, (0, 20, 25)),
        number("STRENGTH PER PLAYER %", strength, (0, 20, 10)),
        yes_no("WEAPONS STAY", true, r.weapons_stay),
        yes_no("AMMO STAYS", true, r.ammo_stays),
        yes_no("HEALTH AND ARMOR STAY", true, r.health_armor_stay),
        yes_no("DISABLE SERIOUS BOMBS", true, r.disable_serious_bombs),
    ]
}

/// `r` with what the host chose, `values` in the order of [`offered`]. A rule left alone keeps the exact number it had.
pub(crate) fn chosen(mut r: RulesSettings, values: &[u8]) -> RulesSettings {
    let shown = offered(&r);
    if values.len() != shown.len() {
        return r;
    }
    for (i, (rule, &value)) in shown.iter().zip(values).enumerate() {
        if rule.value == value {
            continue;
        }
        let on = value != 0;
        let number = u32::from(value) * u32::from(rule.range.map_or(1, |(.., unit)| unit));
        match i {
            0 => r.use_lives = on,
            1 => r.max_lives = number,
            2 => r.friendly_fire = on,
            3 => r.respawn_in_place = on,
            4 => r.rocket_jumping = on,
            5 => r.infinite_ammo = on,
            6 => r.enemy_multiplier_per_player = number as i32,
            7 => r.enemy_strength_per_player = number as i32,
            8 => r.weapons_stay = on,
            9 => r.ammo_stays = on,
            10 => r.health_armor_stay = on,
            _ => r.disable_serious_bombs = on,
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(r: &RulesSettings) -> Vec<u8> {
        offered(r).iter().map(|x| x.value).collect()
    }

    #[test]
    fn every_rule_on_the_pages_reaches_the_settings() {
        let start = RulesSettings::default();
        let before = values(&start);
        for i in 0..before.len() {
            let mut v = before.clone();
            v[i] = if v[i] == 0 { 1 } else { v[i] - 1 };
            let after = chosen(start, &v);
            assert_ne!(after, start, "rule {i}");
            assert_eq!(values(&after), v, "rule {i} and only it");
        }
    }

    #[test]
    fn a_number_the_page_cannot_show_stays_until_it_is_changed() {
        let odd = RulesSettings {
            enemy_strength_per_player: 55,
            enemy_multiplier_per_player: -1,
            ..RulesSettings::default()
        };
        assert_eq!(chosen(odd, &values(&odd)), odd);
        assert_eq!(chosen(odd, &[]), odd);
    }
}
