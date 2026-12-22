/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

/// How a status reply lists one player.
#[derive(Clone, Copy)]
pub(crate) enum PlayerLine {
    /// `<score> <ping> "<name>"`
    ScorePingName,
    /// `<userid> <frags> <time> <ping> "<name>" "<skin>" <top> <bottom>`
    QuakeWorld,
}

/// Whether the server passes a quoted rcon argument on as one argument.
#[derive(Clone, Copy)]
pub(crate) enum Quoting {
    Kept,
    /// Also the choice for an engine whose rcon handler was not read:
    /// a value that is safe without quotes is safe either way.
    Lost,
}

/// How the rcon password goes on the wire.
#[derive(Clone, Copy)]
pub(crate) enum PasswordForm {
    /// `rcon <password> <command>`
    Plain,
    /// MVDSV with `sv_crypt_rcon 1`: `rcon <digest><time> <command>`.
    /// `<time>` is the sender's Unix time as 8 bytes, low byte first, each as two
    /// upper-case hex digits. `<digest>` is the SHA-1 of `rcon <password><time> `
    /// followed by each command word and a space, as 40 upper-case hex digits.
    MvdsvDigest,
}

/// Everything that differs between the Quake protocol variants.
/// Each value is sourced in `docs/quake-dialects.md`.
pub(crate) struct Dialect {
    /// Prefix of every request.
    pub oob: &'static [u8],
    /// Complete header of an RCON reply datagram.
    pub reply_header: &'static [u8],
    pub status_request: &'static str,
    /// Complete header of a status reply datagram.
    pub status_header: &'static [u8],
    pub name_key: &'static str,
    pub map_key: &'static str,
    pub max_players_key: &'static str,
    pub player_line: PlayerLine,
    /// The whole reply text for a rejected password.
    pub bad_password: &'static str,
    /// Whether that reply ends the password for the life of the client.
    /// False where the server sends the same text for causes that pass:
    /// MVDSV sends it above its rcon limit and for a clock too far off.
    pub bad_password_latches: bool,
    /// The whole reply text when the server has no password set, if it says so.
    pub no_password: Option<&'static str>,
    pub password_form: PasswordForm,
    /// The longest request line the server reads whole, in bytes.
    pub max_line_len: usize,
    pub quoting: Quoting,
    /// Whether the server turns `%` into `.` while it reads a packet.
    pub rewrites_percent: bool,
}

pub(crate) static QUAKE3: Dialect = Dialect {
    oob: b"\xff\xff\xff\xff",
    reply_header: b"\xff\xff\xff\xffprint\n",
    status_request: "getstatus",
    status_header: b"\xff\xff\xff\xffstatusResponse\n",
    name_key: "sv_hostname",
    map_key: "mapname",
    max_players_key: "sv_maxclients",
    player_line: PlayerLine::ScorePingName,
    bad_password: "Bad rconpassword.\n",
    bad_password_latches: true,
    no_password: Some("No rconpassword set on the server.\n"),
    password_form: PasswordForm::Plain,
    max_line_len: 1023,
    quoting: Quoting::Kept,
    rewrites_percent: true,
};

/// OpenJK words the no-password reply differently from ioquake3.
pub(crate) static JEDI: Dialect = Dialect {
    no_password: Some("No rconpassword set.\n"),
    ..QUAKE3
};

/// Engines that branched off before Quake 3 1.32 and whose rcon handler was not read.
/// They may rebuild the command from its tokens, so quotes count as lost.
pub(crate) static EARLY_QUAKE3: Dialect = Dialect {
    quoting: Quoting::Lost,
    ..QUAKE3
};

pub(crate) static MOHAA: Dialect = Dialect {
    oob: b"\xff\xff\xff\xff\x02",
    reply_header: b"\xff\xff\xff\xff\x01print\n",
    status_header: b"\xff\xff\xff\xff\x01statusResponse\n",
    ..EARLY_QUAKE3
};

pub(crate) static QUAKE2: Dialect = Dialect {
    oob: b"\xff\xff\xff\xff",
    reply_header: b"\xff\xff\xff\xffprint\n",
    status_request: "status",
    status_header: b"\xff\xff\xff\xffprint\n",
    name_key: "hostname",
    map_key: "mapname",
    max_players_key: "maxclients",
    player_line: PlayerLine::ScorePingName,
    bad_password: "Bad rcon_password.\n",
    bad_password_latches: true,
    no_password: None,
    password_form: PasswordForm::Plain,
    max_line_len: 1023,
    quoting: Quoting::Lost,
    rewrites_percent: false,
};

/// Covers id's `qwsv` and MVDSV with `sv_crypt_rcon 0`, which the client cannot tell apart.
pub(crate) static QUAKEWORLD: Dialect = Dialect {
    bad_password_latches: false,
    reply_header: b"\xff\xff\xff\xffn",
    status_header: b"\xff\xff\xff\xffn",
    map_key: "map",
    player_line: PlayerLine::QuakeWorld,
    ..QUAKE2
};

/// MVDSV with its default `sv_crypt_rcon 1`, which refuses the plain password.
pub(crate) static MVDSV: Dialect = Dialect {
    password_form: PasswordForm::MvdsvDigest,
    ..QUAKEWORLD
};
