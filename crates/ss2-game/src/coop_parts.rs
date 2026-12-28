//! Which part of a snapshot takes the bytes (T08-018b): the figures behind the `net_graph` overlay's "snapshot by part" line.
//!
//! `write_snapshot` reads the length of the buffer after each section and hands the difference to a [`SnapshotParts`].
//! That is a few `len()` reads; nothing is written, so the bytes on the wire do not change. The sizes are those of the
//! snapshot as the game writes it: **before** the transport codes it against the last one the client confirmed (delta)
//! and before it packs it into datagrams. They explain what is in a snapshot, not what the wire carried (the overlay's
//! own "in/out B/s" is that).

/// A part of a snapshot, in the order the bytes are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Part {
    /// The first bytes (version, viewer) and every seated player's record.
    Players,
    /// Kills, score, time, secrets, chapter, counter and timer.
    Progress,
    /// The fixed records of the enemies.
    Puppets,
    /// The fixed records of the pickups.
    Items,
    /// The fixed records of the props.
    Props,
    /// The phases of what can be broken.
    Breakables,
    /// The animation state of each enemy.
    PuppetAnims,
    /// The doors.
    Doors,
    /// The movers (lifts, platforms).
    Movers,
    /// The portals.
    Portals,
    /// The diamond hands.
    Hands,
    /// The effects.
    Effects,
    /// The switches.
    Switches,
    /// The tools of the dead.
    Tools,
    /// The flying projectiles.
    Projectiles,
    /// The corpses.
    Corpses,
    /// The level exit and the ids destroyed since.
    Tail,
}

/// How many parts there are.
pub const PART_COUNT: usize = 17;

impl Part {
    /// Every part, in the order of the bytes.
    pub const ALL: [Part; PART_COUNT] = [
        Part::Players,
        Part::Progress,
        Part::Puppets,
        Part::Items,
        Part::Props,
        Part::Breakables,
        Part::PuppetAnims,
        Part::Doors,
        Part::Movers,
        Part::Portals,
        Part::Hands,
        Part::Effects,
        Part::Switches,
        Part::Tools,
        Part::Projectiles,
        Part::Corpses,
        Part::Tail,
    ];

    /// The short word the overlay shows.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Part::Players => "players",
            Part::Progress => "progress",
            Part::Puppets => "puppets",
            Part::Items => "items",
            Part::Props => "props",
            Part::Breakables => "breakables",
            Part::PuppetAnims => "puppet anims",
            Part::Doors => "doors",
            Part::Movers => "movers",
            Part::Portals => "portals",
            Part::Hands => "hands",
            Part::Effects => "effects",
            Part::Switches => "switches",
            Part::Tools => "tools",
            Part::Projectiles => "projectiles",
            Part::Corpses => "corpses",
            Part::Tail => "exit/destroyed",
        }
    }
}

/// The bytes of each part of one snapshot, before delta coding. They add up to the snapshot's length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotParts {
    bytes: [u32; PART_COUNT],
    mark: usize,
}

impl SnapshotParts {
    /// The buffer is `len` bytes long now: everything since the last call belongs to `part`.
    pub(super) fn close(&mut self, part: Part, len: usize) {
        self.bytes[part as usize] = len.saturating_sub(self.mark) as u32;
        self.mark = len;
    }

    /// The bytes of `part`.
    #[must_use]
    pub fn bytes(&self, part: Part) -> u32 {
        self.bytes[part as usize]
    }

    /// The bytes of all parts.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.bytes.iter().sum()
    }
}

/// A smoothed view of the parts over the snapshots sent to one client: each new snapshot moves the figure a tenth of the
/// way to its own, so a spike is seen but a single big one does not make the line jump.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartsAverage {
    avg: [f32; PART_COUNT],
    seen: bool,
}

impl PartsAverage {
    /// How far one snapshot moves the average.
    const WEIGHT: f32 = 0.1;

    /// Takes one more snapshot in.
    pub fn note(&mut self, parts: &SnapshotParts) {
        for (a, b) in self.avg.iter_mut().zip(parts.bytes) {
            *a = if self.seen {
                *a + (b as f32 - *a) * Self::WEIGHT
            } else {
                b as f32
            };
        }
        self.seen = true;
    }

    /// The average bytes per snapshot, the largest `n` parts first (parts that are empty are left out).
    #[must_use]
    pub fn largest(&self, n: usize) -> Vec<(Part, u32)> {
        let mut all: Vec<(Part, u32)> = Part::ALL
            .iter()
            .map(|&p| (p, self.avg[p as usize].round() as u32))
            .filter(|&(_, b)| b > 0)
            .collect();
        // Stable: equal parts stay in the order of the bytes.
        all.sort_by_key(|a| std::cmp::Reverse(a.1));
        all.truncate(n);
        all
    }

    /// The average of the whole snapshot.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.avg.iter().sum::<f32>().round() as u32
    }

    /// Whether any snapshot was taken in.
    #[must_use]
    pub fn seen(&self) -> bool {
        self.seen
    }
}

/// The overlay line for the largest parts: `snapshot parts (avg, before delta): puppets 1200, props 300 of 1800 B`.
#[must_use]
pub fn parts_line(avg: &PartsAverage, n: usize) -> Option<String> {
    if !avg.seen() {
        return None;
    }
    let list: Vec<String> = avg
        .largest(n)
        .into_iter()
        .map(|(p, b)| format!("{} {b}", p.label()))
        .collect();
    Some(format!(
        "snapshot parts (avg, before delta): {} of {} B",
        list.join(", "),
        avg.total()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_measures_each_stretch() {
        let mut p = SnapshotParts::default();
        p.close(Part::Players, 10);
        p.close(Part::Puppets, 110);
        p.close(Part::Tail, 115);
        assert_eq!(p.bytes(Part::Players), 10);
        assert_eq!(p.bytes(Part::Puppets), 100);
        assert_eq!(p.bytes(Part::Tail), 5);
        assert_eq!(p.total(), 115);
    }

    #[test]
    fn largest_orders_and_skips_empty() {
        let mut p = SnapshotParts::default();
        p.close(Part::Players, 50);
        p.close(Part::Progress, 50);
        p.close(Part::Puppets, 450);
        p.close(Part::Items, 470);
        let mut a = PartsAverage::default();
        a.note(&p);
        assert_eq!(
            a.largest(2),
            vec![(Part::Puppets, 400), (Part::Players, 50)]
        );
        assert_eq!(
            parts_line(&a, 2).as_deref(),
            Some("snapshot parts (avg, before delta): puppets 400, players 50 of 470 B")
        );
    }

    #[test]
    fn average_moves_a_tenth() {
        let mut one = SnapshotParts::default();
        one.close(Part::Puppets, 100);
        let mut two = SnapshotParts::default();
        two.close(Part::Puppets, 200);
        let mut a = PartsAverage::default();
        assert!(parts_line(&a, 3).is_none());
        a.note(&one);
        a.note(&two);
        assert_eq!(a.largest(1), vec![(Part::Puppets, 110)]);
    }
}
