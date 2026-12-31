//! T08-171: the team skips a movie together.

use super::*;

const DT: f32 = 0.1;

/// A host and players, each with a movie of so many seconds, or not there yet.
struct Team {
    host: Showing,
    seats: Vec<(Seat, f32)>,
    /// Who has left the movie, and when.
    over: Vec<Option<f32>>,
    time: f32,
}

impl Team {
    fn new(movies: &[f32]) -> Self {
        let mut host = Showing::default();
        host.open(What::Entry);
        Self {
            host,
            seats: movies.iter().map(|s| (Seat::default(), *s)).collect(),
            over: vec![None; movies.len()],
            time: 0.0,
        }
    }

    fn seconds(&mut self, seconds: f32) {
        for _ in 0..(seconds / DT).round() as u32 {
            self.time += DT;
            let notice = Notice::of(self.host.notice(None).word());
            for ((seat, left), over) in self.seats.iter_mut().zip(&mut self.over) {
                *left -= DT;
                seat.through = *left <= 0.0;
                seat.held = *left > 1.0e6;
                if !seat.through && !seat.held {
                    seat.seen += DT;
                }
                if over.is_none() && seat.step(What::Entry, Some(notice)) == Next::Over {
                    *over = Some(self.time);
                }
            }
            let parts: Vec<Part> = self
                .seats
                .iter()
                .map(|(s, _)| Part::of(s.part().word()))
                .collect();
            self.host.step(DT, &parts);
        }
    }
}

#[test]
fn the_words_come_back_as_they_were() {
    for what in [What::Nothing, What::Outro, What::Entry, What::Scene] {
        for over in [false, true] {
            let notice = Notice {
                number: 200,
                what,
                over,
                have: 3,
                need: 4,
            };
            assert_eq!(Notice::of(notice.word()), notice);
        }
    }
    let part = Part {
        number: 255,
        through: true,
        unseen: false,
        held: true,
        skip: false,
    };
    assert_eq!(Part::of(part.word()), part);
    assert_eq!(Part::of(0), Part::default());
}

/// The owner's report: one had skipped and played while the other still saw the movie.
#[test]
fn one_of_two_cannot_skip_alone_and_both_leave_at_once() {
    let mut team = Team::new(&[60.0, 60.0]);
    team.seconds(5.0);
    team.seats[0].0.skip = true;
    team.seconds(5.0);
    assert_eq!(team.over, [None, None]);
    let told = team.host.notice(None);
    assert_eq!((told.have, told.need), (1, 2));
    team.seats[1].0.skip = true;
    team.seconds(1.0);
    assert!(team.over[0].is_some() && team.over[0] == team.over[1]);
}

#[test]
fn most_of_the_team_is_enough() {
    let mut team = Team::new(&[60.0; 3]);
    team.seconds(2.0);
    team.seats[0].0.skip = true;
    team.seats[2].0.skip = true;
    team.seconds(1.0);
    assert!(team.over.iter().all(|t| *t == team.over[0] && t.is_some()));
}

#[test]
fn who_is_alone_skips_at_once() {
    let mut team = Team::new(&[60.0]);
    team.seconds(2.0);
    assert_eq!(team.over, [None]);
    team.seats[0].0.skip = true;
    team.seconds(0.5);
    assert!(team.over[0].is_some());
}

#[test]
fn who_is_through_waits_for_the_others_but_not_for_ever() {
    // The second one's game took ten seconds longer to load.
    let mut team = Team::new(&[20.0, 30.0]);
    team.seconds(25.0);
    assert_eq!(team.over, [None, None], "the first one waits");
    team.seconds(6.0);
    assert!(team.over[0].is_some() && team.over[0] == team.over[1]);
    // The second one's window has lost the focus: his movie stands still.
    let mut team = Team::new(&[20.0, f32::MAX]);
    team.seconds(20.0 + PATIENCE - 1.0);
    assert_eq!(team.over, [None, None]);
    team.seconds(2.0);
    assert!(team.over[0].is_some());
}

#[test]
fn who_comes_when_it_is_over_does_not_see_it() {
    let mut host = Showing::default();
    host.open(What::Outro);
    host.step(DT, &[]);
    let mut late = Seat::default();
    assert_eq!(late.step(What::Outro, Some(host.notice(None))), Next::Over);
    // The next level has movies of its own, and until the host tells of them this one watches by himself.
    late.begin();
    assert_eq!(late.step(What::Entry, Some(host.notice(None))), Next::Alone);
    host.open(What::Entry);
    let on = late.step(What::Entry, Some(host.notice(None)));
    assert!(matches!(on, Next::On { .. }));
}

#[test]
fn a_movie_that_is_over_does_not_end_the_next_one_of_its_kind() {
    // Two levels without a movie at their end.
    let mut host = Showing::default();
    host.open(What::Entry);
    host.step(DT, &[]);
    let mut seat = Seat::default();
    assert_eq!(seat.step(What::Entry, Some(host.notice(None))), Next::Over);
    seat.begin();
    assert_eq!(seat.step(What::Entry, Some(host.notice(None))), Next::Alone);
}

#[test]
fn without_a_word_of_the_host_everybody_watches_for_himself() {
    let mut seat = Seat::default();
    assert_eq!(seat.step(What::Entry, None), Next::Alone);
    assert_eq!(
        seat.step(What::Nothing, Some(Notice::default())),
        Next::Alone
    );
    assert_eq!(seat.part(), Part::default());
}

#[test]
fn the_votes_on_a_scene_are_told_while_no_movie_is_shown() {
    let mut host = Showing::default();
    let told = host.notice(Some((1, 2)));
    assert_eq!((told.what, told.have, told.need), (What::Scene, 1, 2));
    host.open(What::Outro);
    assert_eq!(host.notice(Some((1, 2))).what, What::Outro);
}

/// T08-172: who comes in the middle, or has no such movie, waits for those who watch: he does not end it for them.
#[test]
fn who_has_nothing_to_watch_does_not_cut_the_movie_of_the_others() {
    let mut team = Team::new(&[90.0, 90.0, 0.0]);
    team.seconds(89.0);
    assert_eq!(team.over, [None; 3], "two still watch");
    team.seconds(2.0);
    assert!(team.over.iter().all(|t| *t == team.over[0] && t.is_some()));
    // The others only stand there with their windows in the background: he waits no longer than for one who loads.
    let mut team = Team::new(&[f32::MAX, 0.0]);
    team.seconds(PATIENCE - 1.0);
    assert_eq!(team.over, [None; 2]);
    team.seconds(2.0);
    assert!(team.over[1].is_some());
}

/// T08-172: showings are counted from 1 in every game: one of the game before is not this one.
#[test]
fn a_host_who_counts_from_the_start_again_is_another_one() {
    let mut host = Showing::default();
    host.open(What::Entry);
    host.step(DT, &[]);
    let mut seat = Seat::default();
    assert_eq!(seat.step(What::Entry, Some(host.notice(None))), Next::Over);
    let mut host = Showing::default();
    seat.hear(Some(host.notice(None)));
    seat.begin();
    host.open(What::Entry);
    let on = seat.step(What::Entry, Some(host.notice(None)));
    assert!(matches!(on, Next::On { .. }), "{on:?}");
}
