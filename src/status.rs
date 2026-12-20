/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

use std::collections::BTreeMap;

/// What a game server reports about itself.
/// A field is empty or `None` when the server did not send it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Status {
    pub name: Option<String>,
    pub map: Option<String>,
    pub max_players: Option<u32>,
    pub players: Vec<Player>,
    /// Every server variable the server sent, including the ones above.
    pub vars: BTreeMap<String, String>,
}

/// One connected player.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Player {
    /// The name as the server sends it, with color codes.
    pub name: String,
    pub score: Option<i32>,
    /// Milliseconds.
    pub ping: Option<u32>,
}
