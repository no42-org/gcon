/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! RCON client library for retro game servers.
//!
//! Each protocol family lives behind a Cargo feature.
//! The `quake` feature is enabled by default.

#[cfg(not(feature = "quake"))]
compile_error!("gcon needs at least one protocol family feature, for example `quake`");
