//! The world info's player birth and the end of the campaign (roadmap T09-020g, the Pyramid of
//! `7_7_mental`; the behaviour of `CPlayerPuppetEntity::OnStep` and
//! `CWorldInfoEntity::macGetBornPlayer`/`macTheEndSequence` read in the decompiled game code,
//! `docs/re/chapter-restore-players.md` section 6).
//!
//! * **`PlayerBorn`**: on its first step a new player puppet (the level's start, a respawn)
//!   names itself the world info's born player and sends the world info `PlayerBorn`; scripts
//!   ask `macGetBornPlayer` who it was. The boss chapter of `7_7_mental` mounts the player born
//!   in it into a fighter that way. Here the birth is told on the first trigger tick after the
//!   scripts have booted, so that a script that waits for it at the boot hears it.
//! * **`macTheEndSequence(movie)`**: the end sequence (the level's outro movies, the statistics
//!   screen, then the named movie: `END.ogv`, the ending with the credits) is queued; the world
//!   itself is not changed. The world keeps the movie asked for until the session takes it
//!   ([`GameplayWorld::take_end_sequence`]).
//!
//! The born player is cleared when the tick's scripts have run (the original clears him right
//! after the event is sent; a script reads him in its handler). In a team he is the seat born
//! last (T08-055).

use ss2_sim::EntityId;

use super::{GameplayWorld, player_entity_id};
use crate::macros::{ActionOutcome, MacroValue};

impl GameplayWorld {
    /// A player puppet was made (the level's start or a respawn): `PlayerBorn` is owed.
    pub fn player_born(&mut self) {
        // T08-117: every seat's birth is owed, not only the last one's: two players who come into a level together (the
        // host and a guest that was seated before the scripts first ran) are each told, one to a tick, so that a script
        // that mounts "the born player" mounts both.
        let slot = self.acting_slot;
        if !self.campaign_end.born_queue.contains(&slot) {
            self.campaign_end.born_queue.push(slot);
        }
    }

    /// T08-126: a player who came into a running level is counted by the scripts that make vehicles for the players
    /// of a chapter ([`crate::macros::MacroRuntime::count_players_again`]), so that he has one too.
    pub(super) fn count_players_for_the_scripts(&mut self) {
        let players = self.players.len();
        let running: Vec<EntityId> = self.chapters.current.into_iter().collect();
        let running: Vec<EntityId> = running
            .into_iter()
            .filter(|c| self.chapter_is_running(*c))
            .collect();
        self.macros
            .count_players_again(players, &|c| running.contains(&c));
    }

    /// T08-121: the seats whose birth the world info has not told yet, the oldest first (for the tools that follow a fight).
    #[must_use]
    pub fn births_owed(&self) -> Vec<u32> {
        self.campaign_end.born_queue.clone()
    }

    /// T08-121: the seat `slot` is given up (a player left, or a dedicated server's own seat): the birth it owes is
    /// not told, or a script that mounts "the born player" makes a craft for a player who is not there.
    pub(super) fn forget_owed_birth(&mut self, slot: u32) {
        self.campaign_end.born_queue.retain(|owed| *owed != slot);
    }

    /// The player `macGetBornPlayer` names: the last one born, `None` before any.
    pub(super) fn born_player(&self) -> Option<EntityId> {
        self.campaign_end
            .born
            .then(|| player_entity_id(self.campaign_end.born_slot))
    }

    /// Send the world info `PlayerBorn` when a birth is owed (once the scripts run): the oldest one, one to a tick.
    pub(super) fn announce_born_player(&mut self) {
        // A save of before T08-117 owes one birth by the old flag: it goes first.
        if self.campaign_end.born_pending {
            self.campaign_end.born_pending = false;
            let slot = self.campaign_end.born_slot;
            if !self.campaign_end.born_queue.contains(&slot) {
                self.campaign_end.born_queue.insert(0, slot);
            }
        }
        if self.campaign_end.born_queue.is_empty() {
            return;
        }
        let Some(world_info) = self.music.world_info else {
            return;
        };
        self.campaign_end.born_slot = self.campaign_end.born_queue.remove(0);
        self.campaign_end.born = true;
        self.raise_spawner_event("PlayerBorn", world_info);
    }

    /// The born player is nobody's again once the scripts that waited for him have run
    /// (T09-270: the original clears him right after the event).
    pub(super) fn forget_born_player(&mut self) {
        self.campaign_end.born = false;
    }

    /// `macTheEndSequence` on the world info; `None` for anything else.
    pub(super) fn end_sequence_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if name != "macTheEndSequence" {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        let movie = args.first().and_then(MacroValue::as_str).unwrap_or("");
        self.queue_end_sequence(movie);
        Some(ActionOutcome::Done)
    }

    /// Queue the campaign's end with `movie` (what `macTheEndSequence` does).
    pub(crate) fn queue_end_sequence(&mut self, movie: &str) {
        self.campaign_end.end_sequences.push(movie.to_string());
    }

    /// The movie of the first end sequence not taken yet (T09-269: the host tells its clients).
    #[must_use]
    pub fn pending_end_sequence(&self) -> Option<&str> {
        self.campaign_end.end_sequences.first().map(String::as_str)
    }

    /// The end sequences the scripts asked for since the last call, each by the movie it ends
    /// with (empty: none).
    pub fn take_end_sequence(&mut self) -> Vec<String> {
        std::mem::take(&mut self.campaign_end.end_sequences)
    }
}

/// What this module keeps of the world.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct CampaignEnd {
    /// A player was born and the world info has not told it yet (only saves of before T08-117 have it set: now the
    /// seats owed are in `born_queue`, and this flag is folded into it at the next tick).
    born_pending: bool,
    /// T08-117: the seats born and not told yet by the world info, the oldest first.
    born_queue: Vec<u32>,
    /// A player was born and told (`macGetBornPlayer` names him).
    born: bool,
    /// T08-055: the seat of the birth being told.
    born_slot: u32,
    /// `macTheEndSequence` calls not taken yet, by movie.
    end_sequences: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world_with_info() -> (GameplayWorld, EntityId) {
        let mut world = GameplayWorld::new();
        let info = EntityId::new(7, 0);
        world.music.world_info = Some(info);
        (world, info)
    }

    #[test]
    fn a_born_player_is_told_once_and_named() {
        let (mut world, info) = world_with_info();
        world.set_event_log(true);
        assert_eq!(world.born_player(), None);
        world.announce_born_player();
        assert!(world.take_event_log().is_empty(), "nobody was born");
        world.player_born();
        world.announce_born_player();
        world.announce_born_player();
        assert_eq!(
            world.take_event_log(),
            [("PlayerBorn".to_string(), Some(info))]
        );
        assert_eq!(world.born_player(), Some(player_entity_id(0)));
        world.forget_born_player();
        assert_eq!(
            world.born_player(),
            None,
            "T09-270: named for that tick only"
        );
    }

    /// T08-117: two players who come into a level before its scripts run are each born to the scripts, one to a tick:
    /// before, only the last one was, and the Pyramid's fighter went to him alone.
    #[test]
    fn every_seat_born_before_the_scripts_ran_is_told_in_turn() {
        let (mut world, info) = world_with_info();
        world.set_event_log(true);
        world.player_born();
        world.set_acting_slot(1);
        world.player_born();
        world.player_born();
        world.announce_born_player();
        assert_eq!(world.born_player(), Some(player_entity_id(0)));
        assert_eq!(
            world.take_event_log(),
            [("PlayerBorn".to_string(), Some(info))]
        );
        world.forget_born_player();
        world.announce_born_player();
        assert_eq!(world.born_player(), Some(player_entity_id(1)));
        assert_eq!(
            world.take_event_log(),
            [("PlayerBorn".to_string(), Some(info))]
        );
        world.forget_born_player();
        world.announce_born_player();
        assert!(world.take_event_log().is_empty(), "no third birth");
        assert_eq!(world.born_player(), None);
    }

    /// T08-121: a dedicated server gives up its own seat 0, which was born with the level: the scripts are told of the
    /// players who sit down, not of the empty seat (the Pyramid's script made a fighter for it that nobody rode).
    #[test]
    fn a_seat_given_up_is_not_born_to_the_scripts() {
        let (mut world, info) = world_with_info();
        world.set_event_log(true);
        world.player_born();
        world.set_acting_slot(2);
        world.player_born();
        world.remove_player(0);
        world.announce_born_player();
        assert_eq!(world.born_player(), Some(player_entity_id(2)));
        assert_eq!(
            world.take_event_log(),
            [("PlayerBorn".to_string(), Some(info))]
        );
        world.forget_born_player();
        world.announce_born_player();
        assert!(
            world.take_event_log().is_empty(),
            "only the one who sat down"
        );
    }

    /// T08-117: a save of before the queue owes its one birth by the old flag, and it is still told.
    #[test]
    fn a_birth_owed_by_the_old_flag_of_a_save_is_still_told() {
        let (mut world, info) = world_with_info();
        world.set_event_log(true);
        world.campaign_end.born_pending = true;
        world.campaign_end.born_slot = 1;
        world.announce_born_player();
        assert_eq!(world.born_player(), Some(player_entity_id(1)));
        assert_eq!(
            world.take_event_log(),
            [("PlayerBorn".to_string(), Some(info))]
        );
        world.forget_born_player();
        world.announce_born_player();
        assert!(world.take_event_log().is_empty(), "told once");
    }

    #[test]
    fn the_end_sequence_is_kept_for_the_session() {
        let (mut world, info) = world_with_info();
        let movie = "Content/SeriousSam2/Movies/NTSC/END.ogv";
        let done = world.end_sequence_action(
            &[info],
            "macTheEndSequence",
            &[MacroValue::Str(movie.into())],
        );
        assert_eq!(done, Some(ActionOutcome::Done));
        assert_eq!(world.take_end_sequence(), [movie]);
        assert!(world.take_end_sequence().is_empty());
        let other = EntityId::new(8, 0);
        assert_eq!(
            world.end_sequence_action(&[other], "macTheEndSequence", &[]),
            None
        );
    }
}
