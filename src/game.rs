/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use std::time::Duration;

use crate::protocol::Protocol;
#[cfg(feature = "quake")]
use crate::quake::dialect::{EARLY_QUAKE3, JEDI, MOHAA, MVDSV, QUAKE2, QUAKE3, QUAKEWORLD};

/// A game whose servers gcon can talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Game {
    #[cfg(feature = "quake")]
    Quake3,
    #[cfg(feature = "quake")]
    OpenArena,
    #[cfg(feature = "quake")]
    UrbanTerror,
    #[cfg(feature = "quake")]
    Tremulous,
    #[cfg(feature = "quake")]
    SmokinGuns,
    #[cfg(feature = "quake")]
    ReturnToCastleWolfenstein,
    #[cfg(feature = "quake")]
    EnemyTerritory,
    #[cfg(feature = "quake")]
    JediOutcast,
    #[cfg(feature = "quake")]
    JediAcademy,
    #[cfg(feature = "quake")]
    EliteForce,
    #[cfg(feature = "quake")]
    SoldierOfFortune2,
    #[cfg(feature = "quake")]
    CallOfDuty,
    #[cfg(feature = "quake")]
    CallOfDutyUnitedOffensive,
    #[cfg(feature = "quake")]
    MedalOfHonorAlliedAssault,
    #[cfg(feature = "quake")]
    Quake2,
    #[cfg(feature = "quake")]
    QuakeWorld,
    /// A QuakeWorld server running MVDSV with `sv_crypt_rcon 1`, its default.
    /// The password is sent as a time-stamped SHA-1 digest, never in the clear.
    /// So it may hold any character up to U+00FF, also a space or a control character.
    /// Each is hashed as its Latin-1 byte, so `ö` is 0xF6.
    /// A `server.cfg` saved as UTF-8 holds two other bytes for it.
    /// The server refuses a clock more than 60 s off like a wrong password.
    /// It does the same to a command above 5 per second from all senders together.
    /// A refused command is `Error::Auth`, and the next one asks the server again.
    /// A command with a word that starts with `"` or `//`, with `ÿ`, or with more
    /// than 78 words is `Error::Invalid`: the server would refuse it the same way.
    /// Use [`Game::QuakeWorld`] for MVDSV with `sv_crypt_rcon 0`.
    #[cfg(feature = "quake")]
    QuakeWorldMvdsv,
    /// Any other game on the Quake 3 engine. Uses stock Quake 3 behaviour.
    #[cfg(feature = "quake")]
    OtherIdTech3,
    #[cfg(feature = "goldsrc")]
    HalfLife,
    #[cfg(feature = "goldsrc")]
    CounterStrike16,
    #[cfg(feature = "goldsrc")]
    ConditionZero,
    #[cfg(feature = "goldsrc")]
    DayOfDefeat,
    #[cfg(feature = "goldsrc")]
    TeamFortressClassic,
    /// Any other game or mod on the GoldSrc engine (HLDS).
    #[cfg(feature = "goldsrc")]
    OtherGoldSrc,
    #[cfg(feature = "source")]
    CounterStrikeSource,
    #[cfg(feature = "source")]
    DayOfDefeatSource,
    #[cfg(feature = "source")]
    TeamFortress2,
    #[cfg(feature = "source")]
    HalfLife2Deathmatch,
    #[cfg(feature = "source")]
    GarrysMod,
    #[cfg(feature = "source")]
    Left4Dead2,
    #[cfg(feature = "source")]
    CounterStrikeGlobalOffensive,
    #[cfg(feature = "source")]
    CounterStrike2,
    /// Any other game on the Source engine (SRCDS).
    #[cfg(feature = "source")]
    OtherSource,
    /// Arma 2 and its expansions. RCon listens on the game port, 2302 by default.
    #[cfg(feature = "battleye")]
    Arma2,
    /// Arma 3. Has no default RCon port: give the `RConPort` from `BEServer_x64.cfg`.
    #[cfg(feature = "battleye")]
    Arma3,
    /// DayZ. Has no default RCon port: give the `RConPort` from `BEServer_x64.cfg`.
    #[cfg(feature = "battleye")]
    DayZ,
}

/// What the client needs to know about a game.
pub(crate) struct Profile {
    /// `None` when the game has no default port and the address must name one.
    pub default_port: Option<u16>,
    /// Minimum gap before a command.
    pub pacing: Duration,
    /// Minimum gap before a status query.
    pub status_pacing: Duration,
    pub protocol: Protocol,
}

/// The minimum gaps before a command and before a status query.
type Pacing = (Duration, Duration);

/// The same gap before a command and before a status query, in milliseconds.
#[cfg(any(feature = "quake", feature = "goldsrc", feature = "battleye"))]
const fn shared(ms: u64) -> Pacing {
    (Duration::from_millis(ms), Duration::from_millis(ms))
}

/// ioquake3 drops requests above one per second per address (burst 10).
/// Status requests share that budget with rcon, so Quake 3 games get 1 s.
#[cfg(feature = "quake")]
const QUAKE3_PACING: Pacing = shared(1000);
#[cfg(feature = "quake")]
const DEFAULT_PACING: Pacing = shared(600);
/// HLDS drops packets above 180 per minute per address. A command costs two packets
/// and status up to four, so back-to-back status calls stay at 160.
#[cfg(feature = "goldsrc")]
const GOLDSRC_PACING: Pacing = shared(1500);
/// Commands share one TCP connection, and no limit on them is documented,
/// so they get a short gap.
/// SRCDS answers 3 A2S queries per second per address, averaged over 30 s.
/// A status query sends up to 4, so back-to-back status calls stay under that.
#[cfg(feature = "source")]
const SOURCE_PACING: Pacing = (Duration::from_millis(100), Duration::from_millis(1500));
/// No limit is documented, and the session sends one command at a time.
/// Status is a command too, so it gets the same gap.
#[cfg(feature = "battleye")]
const BATTLEYE_PACING: Pacing = shared(100);

impl Game {
    pub(crate) fn profile(self) -> Profile {
        let (default_port, (pacing, status_pacing), protocol) = match self {
            #[cfg(feature = "quake")]
            Game::Tremulous => (Some(30720), QUAKE3_PACING, Protocol::Quake(&QUAKE3)),
            #[cfg(feature = "quake")]
            Game::JediOutcast => (Some(28070), QUAKE3_PACING, Protocol::Quake(&JEDI)),
            #[cfg(feature = "quake")]
            Game::JediAcademy => (Some(29070), QUAKE3_PACING, Protocol::Quake(&JEDI)),
            #[cfg(feature = "quake")]
            Game::SoldierOfFortune2 => (Some(20100), QUAKE3_PACING, Protocol::Quake(&EARLY_QUAKE3)),
            #[cfg(feature = "quake")]
            Game::EliteForce => (Some(27960), QUAKE3_PACING, Protocol::Quake(&EARLY_QUAKE3)),
            #[cfg(feature = "quake")]
            Game::CallOfDuty | Game::CallOfDutyUnitedOffensive => {
                (Some(28960), QUAKE3_PACING, Protocol::Quake(&QUAKE3))
            }
            // Untested, so it gets the stricter Quake 3 gap.
            #[cfg(feature = "quake")]
            Game::MedalOfHonorAlliedAssault => {
                (Some(12203), QUAKE3_PACING, Protocol::Quake(&MOHAA))
            }
            #[cfg(feature = "quake")]
            Game::Quake2 => (Some(27910), DEFAULT_PACING, Protocol::Quake(&QUAKE2)),
            #[cfg(feature = "quake")]
            Game::QuakeWorld => (Some(27500), DEFAULT_PACING, Protocol::Quake(&QUAKEWORLD)),
            #[cfg(feature = "quake")]
            Game::QuakeWorldMvdsv => (Some(27500), DEFAULT_PACING, Protocol::Quake(&MVDSV)),
            #[cfg(feature = "quake")]
            Game::Quake3
            | Game::OpenArena
            | Game::UrbanTerror
            | Game::SmokinGuns
            | Game::ReturnToCastleWolfenstein
            | Game::EnemyTerritory
            | Game::OtherIdTech3 => (Some(27960), QUAKE3_PACING, Protocol::Quake(&QUAKE3)),
            #[cfg(feature = "goldsrc")]
            Game::HalfLife
            | Game::CounterStrike16
            | Game::ConditionZero
            | Game::DayOfDefeat
            | Game::TeamFortressClassic
            | Game::OtherGoldSrc => (Some(27015), GOLDSRC_PACING, Protocol::GoldSrc),
            #[cfg(feature = "source")]
            Game::CounterStrikeSource
            | Game::DayOfDefeatSource
            | Game::TeamFortress2
            | Game::HalfLife2Deathmatch
            | Game::GarrysMod
            | Game::Left4Dead2
            | Game::CounterStrikeGlobalOffensive
            | Game::CounterStrike2
            | Game::OtherSource => (Some(27015), SOURCE_PACING, Protocol::Source),
            #[cfg(feature = "battleye")]
            Game::Arma2 => (Some(2302), BATTLEYE_PACING, Protocol::BattlEye),
            // The server admin picks the port. A guess would end in a timeout that names no cause.
            #[cfg(feature = "battleye")]
            Game::Arma3 | Game::DayZ => (None, BATTLEYE_PACING, Protocol::BattlEye),
        };
        Profile {
            default_port,
            pacing,
            status_pacing,
            protocol,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `actual` is the same protocol as `expected`.
    fn same(actual: Protocol, expected: Protocol) -> bool {
        match expected {
            #[cfg(feature = "quake")]
            Protocol::Quake(dialect) => {
                matches!(actual, Protocol::Quake(d) if std::ptr::eq(d, dialect))
            }
            #[cfg(feature = "goldsrc")]
            Protocol::GoldSrc => matches!(actual, Protocol::GoldSrc),
            #[cfg(feature = "source")]
            Protocol::Source => matches!(actual, Protocol::Source),
            #[cfg(feature = "battleye")]
            Protocol::BattlEye => matches!(actual, Protocol::BattlEye),
        }
    }

    #[test]
    fn profiles() {
        let mut expected = Vec::new();
        #[cfg(feature = "quake")]
        expected.extend(
            [
                (Game::Quake3, 27960, 1000, 1000, &QUAKE3),
                (Game::OpenArena, 27960, 1000, 1000, &QUAKE3),
                (Game::UrbanTerror, 27960, 1000, 1000, &QUAKE3),
                (Game::Tremulous, 30720, 1000, 1000, &QUAKE3),
                (Game::SmokinGuns, 27960, 1000, 1000, &QUAKE3),
                (Game::ReturnToCastleWolfenstein, 27960, 1000, 1000, &QUAKE3),
                (Game::EnemyTerritory, 27960, 1000, 1000, &QUAKE3),
                (Game::JediOutcast, 28070, 1000, 1000, &JEDI),
                (Game::JediAcademy, 29070, 1000, 1000, &JEDI),
                (Game::EliteForce, 27960, 1000, 1000, &EARLY_QUAKE3),
                (Game::SoldierOfFortune2, 20100, 1000, 1000, &EARLY_QUAKE3),
                (Game::CallOfDuty, 28960, 1000, 1000, &QUAKE3),
                (Game::CallOfDutyUnitedOffensive, 28960, 1000, 1000, &QUAKE3),
                (Game::MedalOfHonorAlliedAssault, 12203, 1000, 1000, &MOHAA),
                (Game::Quake2, 27910, 600, 600, &QUAKE2),
                (Game::QuakeWorld, 27500, 600, 600, &QUAKEWORLD),
                (Game::QuakeWorldMvdsv, 27500, 600, 600, &MVDSV),
                (Game::OtherIdTech3, 27960, 1000, 1000, &QUAKE3),
            ]
            .map(|(game, port, gap, status_gap, dialect)| {
                (game, Some(port), gap, status_gap, Protocol::Quake(dialect))
            }),
        );
        #[cfg(feature = "goldsrc")]
        expected.extend([
            (Game::HalfLife, Some(27015), 1500, 1500, Protocol::GoldSrc),
            (
                Game::CounterStrike16,
                Some(27015),
                1500,
                1500,
                Protocol::GoldSrc,
            ),
            (
                Game::ConditionZero,
                Some(27015),
                1500,
                1500,
                Protocol::GoldSrc,
            ),
            (
                Game::DayOfDefeat,
                Some(27015),
                1500,
                1500,
                Protocol::GoldSrc,
            ),
            (
                Game::TeamFortressClassic,
                Some(27015),
                1500,
                1500,
                Protocol::GoldSrc,
            ),
            (
                Game::OtherGoldSrc,
                Some(27015),
                1500,
                1500,
                Protocol::GoldSrc,
            ),
        ]);
        #[cfg(feature = "source")]
        expected.extend(
            [
                Game::CounterStrikeSource,
                Game::DayOfDefeatSource,
                Game::TeamFortress2,
                Game::HalfLife2Deathmatch,
                Game::GarrysMod,
                Game::Left4Dead2,
                Game::CounterStrikeGlobalOffensive,
                Game::CounterStrike2,
                Game::OtherSource,
            ]
            .map(|game| (game, Some(27015), 100, 1500, Protocol::Source)),
        );
        #[cfg(feature = "battleye")]
        expected.extend(
            [
                (Game::Arma2, Some(2302), 100, 100),
                (Game::Arma3, None, 100, 100),
                (Game::DayZ, None, 100, 100),
            ]
            .map(|(game, port, gap, status_gap)| (game, port, gap, status_gap, Protocol::BattlEye)),
        );
        for (game, port, gap, status_gap, protocol) in expected {
            let profile = game.profile();
            assert_eq!(profile.default_port, port, "{game:?}");
            assert_eq!(profile.pacing, Duration::from_millis(gap), "{game:?}");
            let status_pacing = profile.status_pacing;
            assert_eq!(status_pacing, Duration::from_millis(status_gap), "{game:?}");
            assert!(same(profile.protocol, protocol), "{game:?}");
        }
        #[cfg(feature = "quake")]
        assert_eq!(JEDI.no_password, Some("No rconpassword set.\n"));
    }
}
