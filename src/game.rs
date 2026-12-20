/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use std::time::Duration;

use crate::protocol::Protocol;
#[cfg(feature = "quake")]
use crate::quake::dialect::{EARLY_QUAKE3, JEDI, MOHAA, QUAKE2, QUAKE3, QUAKEWORLD};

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
}

/// What the client needs to know about a game.
pub(crate) struct Profile {
    pub default_port: u16,
    /// Minimum gap before a command.
    pub pacing: Duration,
    /// Minimum gap before a status query.
    pub status_pacing: Duration,
    pub protocol: Protocol,
}

/// ioquake3 drops requests above one per second per address (burst 10).
/// Status requests share that budget with rcon, so Quake 3 games get 1 s.
#[cfg(feature = "quake")]
const QUAKE3_PACING: Duration = Duration::from_millis(1000);
#[cfg(feature = "quake")]
const DEFAULT_PACING: Duration = Duration::from_millis(600);
/// HLDS drops packets above 180 per minute per address. A command costs two packets
/// and status up to four, so back-to-back status calls stay at 160.
#[cfg(feature = "goldsrc")]
const GOLDSRC_PACING: Duration = Duration::from_millis(1500);

impl Game {
    pub(crate) fn profile(self) -> Profile {
        let (default_port, pacing, protocol) = match self {
            #[cfg(feature = "quake")]
            Game::Tremulous => (30720, QUAKE3_PACING, Protocol::Quake(&QUAKE3)),
            #[cfg(feature = "quake")]
            Game::JediOutcast => (28070, QUAKE3_PACING, Protocol::Quake(&JEDI)),
            #[cfg(feature = "quake")]
            Game::JediAcademy => (29070, QUAKE3_PACING, Protocol::Quake(&JEDI)),
            #[cfg(feature = "quake")]
            Game::SoldierOfFortune2 => (20100, QUAKE3_PACING, Protocol::Quake(&EARLY_QUAKE3)),
            #[cfg(feature = "quake")]
            Game::EliteForce => (27960, QUAKE3_PACING, Protocol::Quake(&EARLY_QUAKE3)),
            #[cfg(feature = "quake")]
            Game::CallOfDuty | Game::CallOfDutyUnitedOffensive => {
                (28960, QUAKE3_PACING, Protocol::Quake(&QUAKE3))
            }
            // Untested, so it gets the stricter Quake 3 gap.
            #[cfg(feature = "quake")]
            Game::MedalOfHonorAlliedAssault => (12203, QUAKE3_PACING, Protocol::Quake(&MOHAA)),
            #[cfg(feature = "quake")]
            Game::Quake2 => (27910, DEFAULT_PACING, Protocol::Quake(&QUAKE2)),
            #[cfg(feature = "quake")]
            Game::QuakeWorld => (27500, DEFAULT_PACING, Protocol::Quake(&QUAKEWORLD)),
            #[cfg(feature = "quake")]
            Game::Quake3
            | Game::OpenArena
            | Game::UrbanTerror
            | Game::SmokinGuns
            | Game::ReturnToCastleWolfenstein
            | Game::EnemyTerritory
            | Game::OtherIdTech3 => (27960, QUAKE3_PACING, Protocol::Quake(&QUAKE3)),
            #[cfg(feature = "goldsrc")]
            Game::HalfLife
            | Game::CounterStrike16
            | Game::ConditionZero
            | Game::DayOfDefeat
            | Game::TeamFortressClassic
            | Game::OtherGoldSrc => (27015, GOLDSRC_PACING, Protocol::GoldSrc),
        };
        Profile {
            default_port,
            pacing,
            // Status shares the command budget in every family so far.
            status_pacing: pacing,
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
                (Game::OtherIdTech3, 27960, 1000, 1000, &QUAKE3),
            ]
            .map(|(game, port, gap, status_gap, dialect)| {
                (game, port, gap, status_gap, Protocol::Quake(dialect))
            }),
        );
        #[cfg(feature = "goldsrc")]
        expected.extend([
            (Game::HalfLife, 27015, 1500, 1500, Protocol::GoldSrc),
            (Game::CounterStrike16, 27015, 1500, 1500, Protocol::GoldSrc),
            (Game::ConditionZero, 27015, 1500, 1500, Protocol::GoldSrc),
            (Game::DayOfDefeat, 27015, 1500, 1500, Protocol::GoldSrc),
            (
                Game::TeamFortressClassic,
                27015,
                1500,
                1500,
                Protocol::GoldSrc,
            ),
            (Game::OtherGoldSrc, 27015, 1500, 1500, Protocol::GoldSrc),
        ]);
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
