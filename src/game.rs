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
}

/// What the client needs to know about a game.
pub(crate) struct Profile {
    pub default_port: u16,
    /// Minimum time between two requests to the same server.
    pub pacing: Duration,
    pub protocol: Protocol,
}

/// ioquake3 drops requests above one per second per address (burst 10).
/// Status requests share that budget with rcon, so Quake 3 games get 1 s.
#[cfg(feature = "quake")]
const QUAKE3_PACING: Duration = Duration::from_millis(1000);
#[cfg(feature = "quake")]
const DEFAULT_PACING: Duration = Duration::from_millis(600);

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
        };
        Profile {
            default_port,
            pacing,
            protocol,
        }
    }
}

#[cfg(all(test, feature = "quake"))]
mod tests {
    use super::*;

    #[test]
    fn profiles() {
        let expected = [
            (Game::Quake3, 27960, 1000, &QUAKE3),
            (Game::OpenArena, 27960, 1000, &QUAKE3),
            (Game::UrbanTerror, 27960, 1000, &QUAKE3),
            (Game::Tremulous, 30720, 1000, &QUAKE3),
            (Game::SmokinGuns, 27960, 1000, &QUAKE3),
            (Game::ReturnToCastleWolfenstein, 27960, 1000, &QUAKE3),
            (Game::EnemyTerritory, 27960, 1000, &QUAKE3),
            (Game::JediOutcast, 28070, 1000, &JEDI),
            (Game::JediAcademy, 29070, 1000, &JEDI),
            (Game::EliteForce, 27960, 1000, &EARLY_QUAKE3),
            (Game::SoldierOfFortune2, 20100, 1000, &EARLY_QUAKE3),
            (Game::CallOfDuty, 28960, 1000, &QUAKE3),
            (Game::CallOfDutyUnitedOffensive, 28960, 1000, &QUAKE3),
            (Game::MedalOfHonorAlliedAssault, 12203, 1000, &MOHAA),
            (Game::Quake2, 27910, 600, &QUAKE2),
            (Game::QuakeWorld, 27500, 600, &QUAKEWORLD),
            (Game::OtherIdTech3, 27960, 1000, &QUAKE3),
        ];
        for (game, port, gap, dialect) in expected {
            let profile = game.profile();
            assert_eq!(profile.default_port, port, "{game:?}");
            assert_eq!(profile.pacing, Duration::from_millis(gap), "{game:?}");
            let Protocol::Quake(actual) = profile.protocol;
            assert!(std::ptr::eq(actual, dialect), "{game:?}");
        }
        assert_eq!(JEDI.no_password, Some("No rconpassword set.\n"));
    }
}
