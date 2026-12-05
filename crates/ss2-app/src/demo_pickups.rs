//! The pickups of a demo comparison (`--demo-compare`): the demo records no pickup, but the
//! original player's health and armour only rise by taking something, so every rise is held
//! against what our player took on the same path.

use std::fmt::Write as _;

use ss2_game::items::ItemEffect;

/// How far apart in time a rise of the original's and a pickup of ours may be to be the same one,
/// seconds.
const SAME_PICKUP_SECONDS: f64 = 1.0;

/// Which of the two numbers a rise or a pickup raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Vital {
    Health,
    Armor,
}

impl Vital {
    fn name(self) -> &'static str {
        match self {
            Self::Health => "health",
            Self::Armor => "armour",
        }
    }
}

/// A rise of one of the original player's numbers between two recorded steps.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rise {
    t: f64,
    vital: Vital,
    amount: f64,
}

/// The rises in the per-step table (columns 16 and 17: the original's health and armour); a step
/// without a health (the original had not sent one yet) is skipped.
fn rises(steps: &str) -> Vec<Rise> {
    let mut out = Vec::new();
    let mut previous: Option<(f64, f64)> = None;
    for line in steps.lines().skip(1) {
        let c: Vec<&str> = line.split(',').collect();
        let number = |i: usize| c.get(i).and_then(|v| v.parse::<f64>().ok());
        let (Some(t), Some(health)) = (number(0), number(16)) else {
            continue;
        };
        let armor = number(17).unwrap_or(0.0);
        if let Some((h, a)) = previous {
            for (vital, amount) in [(Vital::Health, health - h), (Vital::Armor, armor - a)] {
                if amount > 0.0 {
                    out.push(Rise { t, vital, amount });
                }
            }
        }
        previous = Some((health, armor));
    }
    out
}

/// What a pickup raises, and by how much at most.
fn raises(effect: ItemEffect) -> Option<(Vital, f64)> {
    match effect {
        ItemEffect::Health { amount, .. } => Some((Vital::Health, f64::from(amount))),
        ItemEffect::Armor { amount, .. } => Some((Vital::Armor, f64::from(amount))),
        _ => None,
    }
}

/// For each rise, the pickup of ours that stands for it: the same number, large enough, within
/// [`SAME_PICKUP_SECONDS`], each pickup used once, the nearest in time first.
fn matched(rises: &[Rise], taken: &[(f64, ItemEffect)]) -> Vec<Option<f64>> {
    let mut used = vec![false; taken.len()];
    rises
        .iter()
        .map(|rise| {
            let best = taken
                .iter()
                .enumerate()
                .filter(|(i, (t, effect))| {
                    !used[*i]
                        && (t - rise.t).abs() <= SAME_PICKUP_SECONDS
                        && raises(*effect)
                            .is_some_and(|(v, most)| v == rise.vital && most >= rise.amount)
                })
                .min_by(|a, b| (a.1.0 - rise.t).abs().total_cmp(&(b.1.0 - rise.t).abs()));
            best.map(|(i, &(t, _))| {
                used[i] = true;
                t
            })
        })
        .collect()
}

/// The report's pickup section: the original's rises, what we took (`taken`: time and effect, in
/// order) and which of the rises we have a pickup for.
pub(crate) fn section(steps: &str, taken: &[(f64, ItemEffect)]) -> String {
    let rises = rises(steps);
    let ours = matched(&rises, taken);
    let mut r = String::from(
        "\n## Pickups\n\nOur player takes what its hull touches on the original's path (health and armour only when it needs them; ammunition and weapons are not collected here). The demo records no pickup: a rise of the original player's health or armour is one.\n\n",
    );
    for vital in [Vital::Health, Vital::Armor] {
        let original: Vec<usize> = (0..rises.len())
            .filter(|&i| rises[i].vital == vital)
            .collect();
        // (`fold`, not `sum`: an empty sum of floats is -0.)
        let gained = original.iter().fold(0.0, |all, &i| all + rises[i].amount);
        let found = original.iter().filter(|&&i| ours[i].is_some()).count();
        let mine: Vec<f64> = taken
            .iter()
            .filter_map(|&(_, e)| raises(e).filter(|(v, _)| *v == vital).map(|(_, a)| a))
            .collect();
        let _ = writeln!(
            r,
            "- {}: the original's rose {} times (+{gained:.0}); we took {} items of it (worth {:.0}); {found} of the original's rises have one of ours within {SAME_PICKUP_SECONDS:.0} s.",
            vital.name(),
            original.len(),
            mine.len(),
            mine.iter().fold(0.0, |all, a| all + a),
        );
    }
    let other = taken.iter().filter(|(_, e)| raises(*e).is_none()).count();
    let _ = writeln!(r, "- Other items we took: {other}.");
    if !rises.is_empty() {
        let _ = writeln!(
            r,
            "\n| Original rise (s) | What | Ours (s) |\n|---|---|---|"
        );
        for (rise, our) in rises.iter().zip(&ours) {
            let _ = writeln!(
                r,
                "| {:.2} | {} +{:.0} | {} |",
                rise.t,
                rise.vital.name(),
                rise.amount,
                our.map_or_else(|| "none".to_string(), |t| format!("{t:.2}")),
            );
        }
    }
    r
}

/// `pickups.csv`: one row per item our player took.
pub(crate) fn csv(taken: &[(f64, ItemEffect)]) -> String {
    let mut r = String::from("t_s,effect\n");
    for (t, effect) in taken {
        let _ = writeln!(r, "{t:.4},\"{effect:?}\"");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(t: f64, health: &str, armor: u32) -> String {
        format!("{t},0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,{health},{armor},0\n")
    }

    #[test]
    fn the_original_s_rises_are_matched_with_our_pickups_of_the_same_kind() {
        let mut steps = String::from("header\n");
        steps += &row(0.0, "", 0);
        steps += &row(1.0, "50", 0);
        steps += &row(2.0, "60", 0);
        steps += &row(3.0, "40", 5);
        steps += &row(9.0, "65", 5);
        let found = rises(&steps);
        assert_eq!(found.len(), 3, "{found:?}");
        let health = |amount| ItemEffect::Health {
            amount,
            fills_above_half: false,
        };
        let armor = ItemEffect::Armor {
            amount: 5.0,
            fills_above_half: true,
        };
        // The first rise has a pickup, the armour one too, the last has one too far off in time.
        let taken = [(2.1, health(10.0)), (3.0, armor), (5.0, health(25.0))];
        assert_eq!(matched(&found, &taken), vec![Some(2.1), Some(3.0), None]);
        let text = section(&steps, &taken);
        assert!(
            text.contains("health: the original's rose 2 times (+35); we took 2"),
            "{text}"
        );
        assert!(text.contains("| 9.00 | health +25 | none |"), "{text}");
        assert_eq!(csv(&taken[..1]).lines().count(), 2);
    }
}
