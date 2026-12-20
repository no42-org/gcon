/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use std::time::Duration;

use crate::quake::dialect::{Dialect, EARLY_QUAKE3, JEDI, MOHAA, QUAKE2, QUAKE3, QUAKEWORLD};

/// A game whose servers gcon can talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Game {
    Quake3,
    OpenArena,
    UrbanTerror,
    Tremulous,
    SmokinGuns,
    ReturnToCastleWolfenstein,
    EnemyTerritory,
    JediOutcast,
    JediAcademy,
    EliteForce,
    SoldierOfFortune2,
    CallOfDuty,
    CallOfDutyUnitedOffensive,
    MedalOfHonorAlliedAssault,
    Quake2,
    QuakeWorld,
    /// Any other game on the Quake 3 engine. Uses stock Quake 3 behaviour.
    OtherIdTech3,
}

/// What the client needs to know about a game.
pub(crate) struct Profile {
    pub default_port: u16,
    /// Minimum time between two requests to the same server.
    pub pacing: Duration,
    pub dialect: &'static Dialect,
}

/// ioquake3 drops requests above one per second per address (burst 10).
/// Status requests share that budget with rcon, so Quake 3 games get 1 s.
const QUAKE3_PACING: Duration = Duration::from_millis(1000);
const DEFAULT_PACING: Duration = Duration::from_millis(600);

impl Game {
    pub(crate) fn profile(self) -> Profile {
        let (default_port, pacing, dialect) = match self {
            Game::Tremulous => (30720, QUAKE3_PACING, &QUAKE3),
            Game::JediOutcast => (28070, QUAKE3_PACING, &JEDI),
            Game::JediAcademy => (29070, QUAKE3_PACING, &JEDI),
            Game::SoldierOfFortune2 => (20100, QUAKE3_PACING, &EARLY_QUAKE3),
            Game::EliteForce => (27960, QUAKE3_PACING, &EARLY_QUAKE3),
            Game::CallOfDuty | Game::CallOfDutyUnitedOffensive => (28960, QUAKE3_PACING, &QUAKE3),
            // Untested, so it gets the stricter Quake 3 gap.
            Game::MedalOfHonorAlliedAssault => (12203, QUAKE3_PACING, &MOHAA),
            Game::Quake2 => (27910, DEFAULT_PACING, &QUAKE2),
            Game::QuakeWorld => (27500, DEFAULT_PACING, &QUAKEWORLD),
            Game::Quake3
            | Game::OpenArena
            | Game::UrbanTerror
            | Game::SmokinGuns
            | Game::ReturnToCastleWolfenstein
            | Game::EnemyTerritory
            | Game::OtherIdTech3 => (27960, QUAKE3_PACING, &QUAKE3),
        };
        Profile {
            default_port,
            pacing,
            dialect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles() {
        assert_eq!(Game::Quake3.profile().default_port, 27960);
        assert_eq!(
            Game::MedalOfHonorAlliedAssault.profile().default_port,
            12203
        );
        assert!(std::ptr::eq(Game::CallOfDuty.profile().dialect, &QUAKE3));
        assert!(std::ptr::eq(
            Game::QuakeWorld.profile().dialect,
            &QUAKEWORLD
        ));
        assert_eq!(Game::Quake2.profile().pacing, Duration::from_millis(600));
        assert_eq!(
            Game::MedalOfHonorAlliedAssault.profile().pacing,
            Duration::from_millis(1000)
        );
        let jedi = Game::JediAcademy.profile().dialect;
        assert!(std::ptr::eq(jedi, &JEDI));
        assert_eq!(jedi.no_password, Some("No rconpassword set.\n"));
    }

    #[test]
    fn quake3_games_respect_the_ioquake3_rate_limit() {
        assert_eq!(Game::Quake3.profile().pacing, Duration::from_millis(1000));
    }
}
