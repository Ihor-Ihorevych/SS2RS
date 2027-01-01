//! The weapons of the other players of a hosted session (T08-041).
//!
//! The session keeps only the last [`NetInput`] of a seat; the weapon data cache and the VFS that a
//! [`PlayerWeapons`] needs live in the app. So the app owns one [`PlayerWeapons`] per non-local
//! seat here, steps it from the seat's input every frame, and fires its shots through the session
//! *as that seat* (`PlaySession::as_seat`), so that bullets, projectiles and damage happen on the
//! host from the seat's own eye and view. The local player's own path (viewmodel, sounds, muzzle
//! flashes) is not shared: a seat has none of those, only the shot itself.
//!
//! The weapon key, the hand grenade and the Serious Bomb's fuse are honoured (T08-043); the shots that
//! were fired are listed for the app, which plays their sound. What a client holds is its own choice, in each hand
//! (T08-092): the seat follows it, and changes no weapon by itself.

use std::collections::BTreeMap;

use ss2_game::auto_aim;
use ss2_game::campaign::PlayerCarry;
use ss2_game::chapter_start::{self, ChapterStart};
use ss2_game::coop::{NetInput, PlayerSlot, held, pressed};
use ss2_game::play::PlaySession;
use ss2_game::play::coop_replication::{self, NetEvent};
use ss2_game::sniper_zoom::{self, SniperZoom, ZoomParams};
use ss2_game::weapon_data::WeaponDataCache;
use ss2_game::weapon_state::WeaponEvent;
use ss2_game::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

/// The weapon a seat starts with when its level names none (the Colt).
const DEFAULT_WEAPON: u16 = 12;

/// How many players who are not here are remembered (T08-022c); the one gone longest is forgotten.
const MAX_AWAY: usize = 16;

/// Who sits in a seat, with the health and armour of the last step.
struct Seated {
    name: String,
    health: f32,
    armor: f32,
}

/// One inventory per non-local seat.
#[derive(Default)]
pub struct SeatWeapons {
    by_slot: BTreeMap<PlayerSlot, PlayerWeapons>,
    /// The `pressed` bits each seat sent last frame (the keys act on their rising edge).
    seen: BTreeMap<PlayerSlot, u16>,
    /// The sniper rifle's zoom numbers, read when the first seat zooms (`Some(None)`: they cannot be read).
    zoom: Option<Option<ZoomParams>>,
    /// The shots of this frame: who, which weapon, how many.
    fired: Vec<(PlayerSlot, u16, u32)>,
    /// The seats whose Serious Bomb went off in this frame (T08-048).
    bombed: Vec<PlayerSlot>,
    /// Who sits in each seat of `by_slot`.
    who: BTreeMap<PlayerSlot, Seated>,
    /// What players who are not here held, by name (T08-022c): brought from the level before or a saved game, or left
    /// behind by a player whose connection broke. Whoever sits down under the name gets it.
    away: Vec<(String, PlayerCarry, Option<EntityId>)>,
}

/// Whether the fire key counts: held, alive and with free hands.
#[must_use]
pub fn fire_held_of(input: &NetInput, alive: bool, riding: bool, hands_busy: bool) -> bool {
    input.buttons & held::FIRE != 0 && alive && !riding && !hands_busy
}

impl SeatWeapons {
    /// The seats of a level that `team` comes into, each player with what he held.
    #[must_use]
    pub fn with_team(team: Vec<(String, PlayerCarry)>) -> Self {
        Self {
            away: team.into_iter().map(|(n, c)| (n, c, None)).collect(),
            ..Self::default()
        }
    }

    /// The same for a saved game in `chapter`: each player comes back to it with what he held there.
    #[must_use]
    pub fn of_a_save(team: Vec<(String, PlayerCarry)>, chapter: Option<EntityId>) -> Self {
        Self {
            away: team.into_iter().map(|(n, c)| (n, c, chapter)).collect(),
            ..Self::default()
        }
    }

    /// What every other player holds, by name, for the next level or a saved game; those who are not here now included.
    #[must_use]
    pub fn team(&self) -> Vec<(String, PlayerCarry)> {
        let mut team = self.here();
        team.extend(self.away.iter().map(|(n, c, _)| (n.clone(), c.clone())));
        team
    }

    /// What every other player who is here now holds, by name.
    #[must_use]
    pub fn here(&self) -> Vec<(String, PlayerCarry)> {
        let here = self.by_slot.iter().filter_map(|(slot, weapons)| {
            let who = self.who.get(slot)?;
            let carry = chapter_start::carry_of(Some(weapons), who.health, who.armor);
            Some((who.name.clone(), carry))
        });
        here.collect()
    }

    /// Put the weapons of players who left aside, for when they come back.
    fn part(&mut self, session: &PlaySession) {
        let gone: Vec<PlayerSlot> = self
            .who
            .iter()
            .filter(|(slot, who)| session.player_name(**slot) != Some(who.name.as_str()))
            .map(|(slot, _)| *slot)
            .collect();
        for slot in gone {
            self.seen.remove(&slot);
            if let (Some(who), Some(weapons)) = (self.who.remove(&slot), self.by_slot.remove(&slot))
            {
                let carry = chapter_start::carry_of(Some(&weapons), who.health, who.armor);
                let chapter = session.gameplay().current_chapter();
                self.away.push((who.name, carry, chapter));
            }
        }
        let over = self.away.len().saturating_sub(MAX_AWAY);
        self.away.drain(..over);
    }

    /// What the player `name` left here, and in which chapter, taken once. Upper and lower case are the same, as for his
    /// lives and score.
    fn take_away(&mut self, name: &str) -> Option<(PlayerCarry, Option<EntityId>)> {
        let name = name.to_lowercase();
        // The newest: a player may have left more than once.
        let at = (self.away.iter()).rposition(|(n, ..)| n.to_lowercase() == name)?;
        let (_, carry, chapter) = self.away.remove(at);
        Some((carry, chapter))
    }

    /// Step every seated player but the local one by `dt`.
    pub fn step(
        &mut self,
        session: &mut PlaySession,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        dt: f32,
    ) {
        let local = session.local_player();
        let seated = session.seated();
        session.coop_shots_are_told();
        self.part(session);
        for slot in seated.into_iter().filter(|s| *s != local) {
            self.step_seat(session, slot, cache, vfs, dt);
        }
    }

    /// The weapons of the seat `slot`, for a test that puts something in his hands.
    #[cfg(test)]
    pub fn of_mut(&mut self, slot: PlayerSlot) -> Option<&mut PlayerWeapons> {
        self.by_slot.get_mut(&slot)
    }

    /// The shots the seats fired in the last [`Self::step`] (who, which weapon, how many); taken once.
    pub fn take_fired(&mut self) -> Vec<(PlayerSlot, u16, u32)> {
        std::mem::take(&mut self.fired)
    }

    /// The seats whose Serious Bomb went off in the last [`Self::step`]; taken once.
    pub fn take_bombed(&mut self) -> Vec<PlayerSlot> {
        std::mem::take(&mut self.bombed)
    }

    fn step_seat(
        &mut self,
        session: &mut PlaySession,
        slot: PlayerSlot,
        cache: &mut WeaponDataCache,
        vfs: &dyn Vfs,
        dt: f32,
    ) {
        let Some(input) = session.take_weapon_input(slot) else {
            return;
        };
        // A death or a continue gives the seat its chapter's weapons again.
        let boot = session.as_seat(slot, |s| s.take_boot()).flatten();
        if !self.by_slot.contains_key(&slot) {
            let name = session.player_name(slot).unwrap_or_default().to_owned();
            let carried = self.take_away(&name);
            // T09-834, T09-933: he joins at the chapter the team is in, with or without weapons of his own.
            let joined = match &carried {
                Some((carry, left)) => session.return_inventory(carry, *left),
                None => session.join_inventory(),
            };
            let mut start = joined.unwrap_or_else(|| {
                ChapterStart::default().level_start(carried.as_ref().map(|(carry, _)| carry))
            });
            if start.preferred_weapon.is_none() {
                start.preferred_weapon = Some(DEFAULT_WEAPON.to_string());
            }
            if carried.is_some() {
                session.as_seat(slot, |s| {
                    s.raise_vitals_floor(start.health as f32, start.armor as f32);
                });
            }
            let auto = AutoChangeWeapon::Off;
            let armed = chapter_start::armed(&start, DEFAULT_WEAPON, auto, cache, vfs);
            // T09-835: what he came in with, the chapter's additions and all, is what a restart gives him back.
            let vitals = session.as_seat(slot, |s| (s.vitals().health(), s.vitals().armor()));
            let (health, armor) = vitals.unwrap_or_default();
            let carry = chapter_start::carry_of(Some(&armed), health, armor);
            session.add_checkpoint_seat(&name, carry);
            self.by_slot.insert(slot, armed);
            let who = Seated {
                name,
                health: 0.0,
                armor: 0.0,
            };
            self.who.insert(slot, who);
        }
        let Some(weapons) = self.by_slot.get_mut(&slot) else {
            return;
        };
        if let Some(who) = self.who.get_mut(&slot) {
            let vitals = session.as_seat(slot, |s| (s.vitals().health(), s.vitals().armor()));
            (who.health, who.armor) = vitals.unwrap_or_default();
        }
        if let Some(boot) = boot {
            let before = session
                .as_seat(slot, |s| {
                    chapter_start::carry_of(
                        Some(&*weapons),
                        s.vitals().health(),
                        s.vitals().armor(),
                    )
                })
                .unwrap_or_default();
            if let Some(start) = session.boot_inventory_of(slot, boot, &before) {
                *weapons =
                    chapter_start::armed(&start, DEFAULT_WEAPON, AutoChangeWeapon::Off, cache, vfs);
            }
        }
        let seen_pressed = self.seen.insert(slot, input.pressed).unwrap_or_default();
        // T08-092: his hands hold what he sees in them. (A client that has not said keeps what the seat has.)
        if input.weapon != 0 {
            weapons.follow(
                crate::coop_keys::weapon_of(input.weapon),
                crate::coop_keys::weapon_of(input.left_weapon),
            );
        }
        // T08-092: a scoped shot does the rifle file's zoomed damage.
        let scoped = input.buttons & held::ZOOMED != 0
            && weapons.current() == Some(sniper_zoom::SNIPER)
            && !weapons.fires_separately();
        let (fov, damage) = if scoped {
            let zoom = self
                .zoom
                .get_or_insert_with(|| sniper_zoom::load_zoom_params(vfs, false).ok());
            zoom.map_or((1.0, 1.0), |params| {
                let mut zoom = SniperZoom::new(params);
                zoom.toggle();
                (zoom.fov_multiplier(), zoom.damage_scale())
            })
        } else {
            (1.0, 1.0)
        };
        session.as_seat(slot, |s| s.set_sniper_zoom(fov, damage));
        if crate::coop_keys::rising(seen_pressed, input.pressed, pressed::GRENADE) {
            // T08-066: the grenade is judged against the targets where the thrower saw them.
            // T08-070: it carries the sequence of the client's predicted grenade, for that one to be replaced.
            let thrown = session.with_rewound_world(input.view_tick, |world| {
                world.set_launch_shot(input.fire_seq);
                let thrown = world.as_seat(slot, |s| {
                    s.with_aim_of(&input, |s| {
                        s.throw_hand_grenade(weapons.ammo_mut(), false, vfs)
                    })
                });
                world.set_launch_shot(0);
                thrown
            });
            match thrown {
                Some(Ok(Some(_))) => weapons.mark_busy(),
                Some(Err(e)) => {
                    tracing::warn!(?slot, error = %e, "a seat's hand grenade could not be thrown");
                }
                Some(Ok(None)) | None => {}
            }
        }
        // T09-892: the same reload as on his own machine, or the two would count his magazine apart.
        if crate::coop_keys::rising(seen_pressed, input.pressed, pressed::RELOAD) {
            weapons.ask_reload();
        }
        // T09-821: a ride puts this seat's weapons down too, on the host that fires them.
        // T08-160: and nobody shoots into a scene: his own machine stops him only once it has heard of it.
        let (alive, put_down, busy) = session
            .as_seat(slot, |s| {
                let scene = s.gameplay().current_camera().is_some();
                (
                    s.vitals().is_alive(),
                    s.weapons_put_down(),
                    s.hands_busy() || scene,
                )
            })
            .unwrap_or_default();
        session.sync_weapon_rules(weapons);
        let events = step_hands(weapons, &input, (alive, put_down, busy), dt, cache, vfs);
        // T08-092: his shots bend by his own option and his own guns, not by those of the host's player.
        let hands = auto_aim::hands_support(weapons.current(), weapons.left_weapon());
        let hosts = session.swap_auto_aim((input.buttons & held::AUTO_AIM != 0, hands));
        for event in events {
            // The Serious Bomb's fuse ran out: everything that lives dies (the white-out is the local player's).
            if let InventoryEvent::Weapon {
                event: WeaponEvent::FuseBurned,
                ..
            } = event
            {
                let killed = session.as_seat(slot, |s| s.explode_serious_bomb());
                tracing::info!(?slot, ?killed, "a seat's Serious Bomb went off");
                self.bombed.push(slot);
                coop_replication::queue_event(session, &NetEvent::BombExploded { slot });
                continue;
            }
            let (weapon, count, fire_power) = match event {
                InventoryEvent::Weapon {
                    weapon,
                    event: WeaponEvent::Fired { count, fire_power },
                }
                | InventoryEvent::Left {
                    weapon,
                    event: WeaponEvent::Fired { count, fire_power },
                } => (weapon, count, fire_power),
                _ => continue,
            };
            self.fired.push((slot, weapon, count));
            // T08-175: and the other guests hear and see it now.
            session.coop_note_shot(slot, weapon);
            // T08-043: the shot meets the targets where the shooter saw them.
            // T08-067: its missiles carry the shooter's fire sequence, for the client's own predicted one to match.
            let shot = session.with_rewound_world(input.view_tick, |world| {
                world.set_launch_shot(input.fire_seq);
                let shot = world.as_seat(slot, |s| {
                    s.with_aim_of(&input, |s| {
                        let (power, parts) = (fire_power, &mut []);
                        s.fire_weapon_shot_from(weapon, power, count, None, false, vfs, parts)
                    })
                });
                world.set_launch_shot(0);
                shot
            });
            if let Some(Err(e)) = shot {
                tracing::warn!(?slot, weapon, error = %e, "a seat's weapon could not fire");
            }
        }
        session.swap_auto_aim(hosts);
        // Ammunition and weapons lying around are the seat's to pick up too.
        // T08-045: and the client of the seat is told what each one gave, for its HUD line.
        let picked = session
            .as_seat(slot, |s| s.collect_pickups(Some(&mut *weapons)))
            .unwrap_or_default();
        for p in picked {
            let event = NetEvent::ItemTaken {
                slot,
                effect: p.effect,
                full: p.full,
            };
            coop_replication::queue_event(session, &event);
        }
        session.set_held_weapon(slot, weapons.current());
        session.set_held_left_weapon(slot, weapons.left_weapon());
        // T08-045: the seat's weapons and ammunition are what its client shows.
        session.set_seat_inventory(slot, weapons.inventory_net());
    }
}

/// One step of a seat's weapons under its client's `input`, for a player who is `alive`, whose ride has his weapons
/// `put_down` and whose hands are `busy`.
fn step_hands(
    weapons: &mut PlayerWeapons,
    input: &NetInput,
    (alive, put_down, busy): (bool, bool, bool),
    dt: f32,
    cache: &mut WeaponDataCache,
    vfs: &dyn Vfs,
) -> Vec<InventoryEvent> {
    weapons.set_alt_trigger(input.buttons & held::ALT_FIRE != 0 && alive && !put_down && !busy);
    let mut events = weapons.set_riding(put_down, cache, vfs);
    if !alive {
        events.extend(weapons.drop_charges());
    }
    events.extend(weapons.step(dt, fire_held_of(input, alive, put_down, busy), cache, vfs));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> PlaySession {
        let room = std::sync::Arc::new(ss2_world::scene::LevelScene::test_room());
        let physics = ss2_world::collision::build_static(&room).unwrap();
        PlaySession::new(room, physics)
    }

    /// The team as `(name, owns the minigun, bullets)`.
    fn held_by(seats: &SeatWeapons) -> Vec<(String, bool, Option<u32>)> {
        let of = |(name, c): (String, PlayerCarry)| {
            (
                name,
                c.weapons.contains_key("5"),
                c.ammo.get("Bullets").copied(),
            )
        };
        seats.team().into_iter().map(of).collect()
    }

    /// T08-022c: a joined player keeps the weapons through a level change, and through a broken connection.
    #[test]
    fn a_player_gets_back_what_he_held_by_his_name() {
        let vfs = ss2_vfs::MemoryVfs::new();
        let mut cache = WeaponDataCache::new(false);
        let ann = PlayerCarry {
            health: 150,
            armor: 40,
            weapons: [("5".to_string(), 1)].into(),
            ammo: [("Bullets".to_string(), 77)].into(),
            ..PlayerCarry::default()
        };
        let mut seats = SeatWeapons::with_team(vec![("Ann".into(), ann)]);
        let mut s = session();
        assert!(s.seat_player(PlayerSlot(1), "Bob") && s.seat_player(PlayerSlot(2), "Ann"));
        seats.step(&mut s, &mut cache, &vfs, 0.01);
        let both = [
            ("Bob".to_string(), false, None),
            ("Ann".to_string(), true, Some(77)),
        ];
        assert_eq!(held_by(&seats), both);
        assert!(s.player_info(PlayerSlot(2)).unwrap().health >= 150.0);

        // Ann's connection breaks; she comes back into Bob's old seat.
        s.unseat_player(PlayerSlot(2));
        s.unseat_player(PlayerSlot(1));
        assert!(s.seat_player(PlayerSlot(1), "Ann"));
        seats.step(&mut s, &mut cache, &vfs, 0.01);
        assert_eq!(held_by(&seats), [both[1].clone(), both[0].clone()]);
    }

    /// T09-933: his weapons are his in whatever case he writes his name, as his score is.
    #[test]
    fn a_name_in_other_letters_gets_the_same_weapons() {
        let carry = PlayerCarry {
            health: 90,
            ..PlayerCarry::default()
        };
        let mut seats = SeatWeapons::with_team(vec![("Ann".into(), carry.clone())]);
        assert!(seats.take_away("Anna").is_none());
        assert_eq!(seats.take_away("ANN"), Some((carry, None)));
        assert!(seats.take_away("Ann").is_none(), "once");
    }

    /// T08-092: the view behind him and the scope reach the host's copy of the player.
    #[test]
    fn a_seat_aims_as_its_client_does() {
        let vfs = ss2_vfs::MemoryVfs::new();
        let mut cache = WeaponDataCache::new(false);
        let mut seats = SeatWeapons::default();
        let mut s = session();
        let slot = PlayerSlot(1);
        assert!(s.seat_player(slot, "Bob"));
        let behind = NetInput {
            buttons: held::THIRD_PERSON | held::ZOOMED,
            ..NetInput::default()
        };
        let mut frame = |s: &mut PlaySession, input: NetInput| {
            s.step_seats(&[(slot, input)], 0.01);
            seats.step(s, &mut cache, &vfs, 0.01);
            s.as_seat(slot, |s| (s.third_person(), s.is_zoomed()))
                .unwrap()
        };
        assert_eq!(frame(&mut s, behind), (true, false), "no rifle, no scope");
        assert_eq!(frame(&mut s, NetInput::default()), (false, false));
        assert!(!s.third_person(), "the host's own view is his");
        assert_eq!(
            s.swap_auto_aim((true, true)),
            (true, false),
            "his auto-aim is untouched"
        );
    }

    /// T08-182: a host whose frame runs two ticks steps the weapons once: a shot that was over by the second tick counts, once.
    #[test]
    fn a_quick_shot_between_two_ticks_of_one_frame_is_not_lost() {
        let mut s = session();
        let slot = PlayerSlot(1);
        assert!(s.seat_player(slot, "Bob"));
        let fire = NetInput {
            buttons: held::FIRE | held::CROUCH,
            ..NetInput::default()
        };
        s.step_seats(&[(slot, fire)], 0.01);
        s.step_seats(&[(slot, NetInput::default())], 0.01);
        assert_eq!(s.last_input(slot).unwrap().buttons, 0);
        assert_eq!(s.take_weapon_input(slot).unwrap().buttons, held::FIRE);
        assert_eq!(s.take_weapon_input(slot).unwrap().buttons, 0);
        // Held on, every frame has it.
        s.step_seats(&[(slot, fire)], 0.01);
        for _ in 0..2 {
            assert_eq!(s.take_weapon_input(slot).unwrap().buttons, fire.buttons);
        }
    }

    /// T08-196: such a shot goes where the tick it was pressed in aimed, and is judged by what that one saw.
    #[test]
    fn a_shot_goes_where_the_tick_of_its_press_aimed() {
        let mut s = session();
        let slot = PlayerSlot(1);
        assert!(s.seat_player(slot, "Bob"));
        let at = |tick: u32, buttons, pressed| NetInput {
            buttons,
            pressed,
            yaw: tick as f32 * 0.1,
            pitch: tick as f32 * -0.1,
            view_tick: 100 + tick,
            fire_seq: tick as u8,
            ..NetInput::default()
        };
        let mut frame = |inputs: &[NetInput]| {
            for input in inputs {
                s.step_seats(&[(slot, *input)], 0.01);
            }
            let input = s.take_weapon_input(slot).unwrap();
            let aim = s.as_seat(slot, |s| {
                let turned = s.with_aim_of(&input, |s| s.camera().forward());
                (turned, s.camera().forward())
            });
            let (turned, after) = aim.unwrap();
            let last = inputs.last().unwrap();
            let ahead = |i: &NetInput| {
                let (up, flat) = (i.pitch.sin(), i.pitch.cos());
                [-i.yaw.sin() * flat, up, -i.yaw.cos() * flat]
            };
            for (got, asked) in [(turned, &input), (after, last)] {
                let off = ahead(asked).into_iter().zip(got.to_array());
                assert!(off.into_iter().all(|(a, b)| (a - b).abs() < 1.0e-4));
            }
            (input.view_tick, input.fire_seq)
        };
        let idle = |tick| at(tick, 0, 0);
        let fire = |tick| at(tick, held::FIRE, 0);
        let throw = |tick| at(tick, 0, pressed::GRENADE);
        assert_eq!(frame(&[idle(1), fire(2), idle(3)]), (102, 2), "a tap");
        assert_eq!(frame(&[idle(1), throw(2), throw(3)]), (102, 2), "a throw");
        assert_eq!(frame(&[idle(1), fire(2), fire(3)]), (102, 2), "a burst");
        assert_eq!(frame(&[fire(4), fire(5)]), (105, 5), "held on");
        assert_eq!(frame(&[idle(6), idle(7)]), (107, 7), "nothing");
    }

    /// T09-821: the host's copy of a seat's weapons goes down with its ride and comes back after it.
    #[test]
    fn a_ride_puts_a_seat_s_weapons_down_on_the_host() {
        let vfs = ss2_vfs::MemoryVfs::new();
        let mut cache = WeaponDataCache::new(false);
        let mut weapons = PlayerWeapons::new(
            ss2_game::weapon_switch::starting_weapons(false),
            AutoChangeWeapon::Off,
            DEFAULT_WEAPON,
            &mut cache,
            &vfs,
        );
        for put_down in [true, false] {
            let who = (true, put_down, false);
            step_hands(
                &mut weapons,
                &NetInput::default(),
                who,
                0.01,
                &mut cache,
                &vfs,
            );
            assert_eq!(weapons.put_down_for_ride(), put_down);
        }
    }

    #[test]
    fn only_a_living_free_handed_player_fires() {
        let input = NetInput {
            buttons: held::FIRE,
            ..Default::default()
        };
        assert!(fire_held_of(&input, true, false, false));
        assert!(!fire_held_of(&input, false, false, false));
        assert!(!fire_held_of(&input, true, true, false));
        assert!(!fire_held_of(&input, true, false, true));
        assert!(!fire_held_of(&NetInput::default(), true, false, false));
    }
}
