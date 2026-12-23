# Quake dialects

Every value below is read from engine source, was probed on a real server, or is marked `unverified`.
State `source` means the file was read while writing this page.
State `lab` means the fact was probed with `integration/quake_probe.py` on the servers listed under "Real Quake 3 servers" and "Real Quake 2 and QuakeWorld servers".
Paths are relative to the GitHub repository named in the heading.

## QUAKE3 (ioquake/ioq3)

| Field | Value | Source | State |
|---|---|---|---|
| oob prefix | `FF FF FF FF` | `code/server/sv_main.c`, `NET_OutOfBandPrint` calls | source, lab |
| reply header | `FF FF FF FF` + `print\n` | `SV_FlushRedirect` in `code/server/sv_main.c` | source, lab |
| status request | `getstatus` | `SV_ConnectionlessPacket`, `Q_stricmp(c, "getstatus")` | source, lab |
| status header | `FF FF FF FF` + `statusResponse\n` | `SVC_Status`, format `"statusResponse\n%s\n%s"` | source, lab |
| player line | `%i %i "%s"` (score, ping, name) | `SVC_Status` | source, lab |
| name, map, max keys | `sv_hostname`, `mapname`, `sv_maxclients` | `integration/quake_probe.py`, the `statusResponse` of all three servers | lab |
| bad password | `Bad rconpassword.\n` | `SVC_RemoteCommand` | source, lab |
| no password | `No rconpassword set on the server.\n` | `SVC_RemoteCommand` | source, lab |
| line length | 1023 bytes for the whole line `rcon <password> <command>` | `SV_ConnectionlessPacket` reads the line with `MSG_ReadStringLine`, which stops at `MAX_STRING_CHARS - 1` in `code/qcommon/msg.c` | source |
| packet text | `%` and bytes above 127 become `.`. id's 1.32b rewrites only `%`. A byte above 127 stays in the line, and `Cmd_TokenizeString` reads it as whitespace outside quotes, because it compares a signed `char` with `' '`: `echo Jörg x` printed `J rg x`. Inside quotes the byte is kept: `echo "Jörg" x` printed `Jörg x`. Both ioquake3 builds printed `J..rg x` for each. | `MSG_ReadStringLine` in `code/qcommon/msg.c`. For id's 1.32b the same function and `Cmd_TokenizeString` in `code/qcommon/cmd.c` of id-Software/Quake-III-Arena | source, lab |
| quoting | kept | `SVC_RemoteCommand` steps through `Cmd_Cmd()` past `rcon` and the password and passes the rest unchanged to `Cmd_ExecuteString` | source, lab |
| reply chunk | 1008 bytes A `cvarlist` reply came as 5 or 6 datagrams, each with its own `print\n` header, the largest 1017 bytes with the header, all within one millisecond. | `SV_OUTPUTBUF_LENGTH (1024 - 16)` | source, lab |
| flood limit | per address: burst 10, one token per 1000 ms The ioquake3 of 2013 answered 10 of 30 `getstatus` requests sent at once. The two older servers answered all 30. | `SVC_RateLimitAddress( from, 10, 1000 )` in `SVC_Status`, `SVC_RemoteCommand` | source, lab |
| status shares limit | yes, same per-address bucket as rcon | `SVC_BucketForAddress` keys on the address only | source |
| bad password limit | global: burst 10, one token per 1000 ms | `SVC_RateLimit( &bucket, 10, 1000 )` | source |
| rcon gap, older servers | id's 1.32b and the ioquake3 of 2009 drop an `rcon` datagram that follows another within 500 ms, from any address and socket, without a reply. A second command 100 or 400 ms after the first got no answer, one 600 or 1100 ms after it did. The ioquake3 of 2013 answered all four. | `integration/quake3_probe.py` | lab |

The sustained limit of one request per second is stricter than one per 600 ms.
All Quake 3 dialect games use a pacing of 1000 ms.
That also covers the 500 ms gap of the older servers for one client.
The older gap counts every sender, so two programs that send within 500 ms of each other lose the second command, and gcon reports a timeout.

## Real Quake 3 servers

`make quake` passed against each of these on 2026-12-22, all on Linux with the map `q3dm17`.
The rows with state `lab` above were probed on them.

| Server | Version string |
|---|---|
| id Software's point release 1.32b | `Q3 1.32b linux-i386 Nov 14 2002` |
| ioquake3, build of 2009 | `ioq3 1.36 linux-x86_64 Apr 12 2009` |
| ioquake3, build of 2013 | `ioq3 1.36_GIT_bc2efc4-2013-12-17` |

Not probed: the 1023-byte line length, the bad password limit, and a server with human players.
The player lines came from bots, which report ping 0.

## Server setup for `make quake`

A server needs `pak0.pk3` of a bought Quake 3 in `baseq3`, and `pak1.pk3` to `pak8.pk3` of the 1.32 point release.

```sh
./ioq3ded.x86_64 +set dedicated 1 +set net_port 27960 +set rconpassword secret +map q3dm17
```

- `make quake` reads `GCON_QUAKE_ADDRESS` and `GCON_QUAKE_PASSWORD`.
  `GCON_QUAKE_GAME` is `Quake3`, `Quake2`, `QuakeWorld` or `QuakeWorldMvdsv`, and `Quake3` without it.
  `GCON_QUAKE_MAP` names a map other than `q3dm17`, `q2dm1` or `dm4`.
- On Quake 3 one test adds two bots and kicks every bot again, so use a server of your own.
- id's `q3ded` of 1.32b is a 32-bit program and stops when its standard input ends.
  Keep the input open, for example with `tail -f /dev/null | ./q3ded ...`.
- Quake 2 needs `pak0.pak` of a bought Quake 2 in `baseq2`, and `pak1.pak` for the map `q2dm1`.
  QuakeWorld needs `pak0.pak` and `pak1.pak` of a bought Quake in `id1`, and `qwprogs.dat` in `qw`.

```sh
q2ded +set port 27910 +set deathmatch 1 +set rcon_password secret +map q2dm1
mvdsv -port 27500
```

- A QuakeWorld server splits a command line value at `-`.
  Put `rcon_password`, `hostname` and `map dm4` into `qw/server.cfg` instead.
- MVDSV needs `sv_crypt_rcon 0` in `qw/server.cfg`, see "MVDSV" below.
- id's `quake2` of 3.20 and `qwsv` of 2.30 copy overlapping buffers with `memcpy` and `strcpy`.
  On a current libc `qwsv` then reads its `server.cfg` wrong, for example `rcon_password` as `Unknown command "rco"`.
  A preloaded library that maps both to `memmove` fixes it.

## QUAKE3 variants

| Engine | Finding | State |
|---|---|---|
| id-Software/RTCW-MP `src/server/sv_main.c` | Same `statusResponse` and player line. Messages `Bad rconpassword.` and `No rconpassword set on the server.` Reply chunk is `256 - 16`. `SVC_RemoteCommand` drops any rcon that comes within 500 ms of the previous one, from any address (`time < lasttime + 500`). The 1000 ms pacing covers it. | source |
| id-Software/Enemy-Territory `src/server/sv_main.c` | Same as RTCW-MP, including the 500 ms rcon limit. | source |
| JACoders/OpenJK `codemp/server/sv_main.cpp` (Jedi Academy) | Same `statusResponse` and player line. `SVC_RemoteCommand` prints `No rconpassword set.\n`, which differs from the QUAKE3 value. Per-address limit is configurable with `sv_maxOOBRateIP`, default not read. | source |
| Jedi Outcast | No source read. Shares the JEDI dialect on the assumption that it matches Jedi Academy. | unverified |
| Call of Duty, United Offensive, Soldier of Fortune 2 | No engine source. Assumed to follow stock Quake 3. | unverified |
| Urban Terror, Tremulous, Smokin' Guns, OpenArena, Elite Force | Not read. Assumed to follow ioquake3. | unverified |

## JEDI

Equal to QUAKE3 except for the no-password reply.
Used by Jedi Academy and, unverified, Jedi Outcast.

| Field | Value | Source | State |
|---|---|---|---|
| no password | `No rconpassword set.\n` | OpenJK `codemp/server/sv_main.cpp`, `SVC_RemoteCommand` | source |

## MOHAA

No engine source.
Values come from third-party client behaviour (the `02` request and `01` reply prefix) and are not checked here.

| Field | Value | State |
|---|---|---|
| oob prefix | `FF FF FF FF 02` | unverified |
| reply header | `FF FF FF FF 01` + `print\n` | unverified |
| status header | `FF FF FF FF 01` + `statusResponse\n` | unverified |
| quoting | lost | unverified |
| line length | 1023 bytes, assumed from QUAKE3. If the real limit is shorter, the server cuts the line and gcon still reports success. | unverified |
| other fields | as QUAKE3 | unverified |

## QUAKE2 (id-Software/Quake-2)

| Field | Value | Source | State |
|---|---|---|---|
| oob prefix | `FF FF FF FF` | `Netchan_OutOfBandPrint` in `server/sv_main.c` | source, lab |
| reply header | `FF FF FF FF` + `print\n` | `SV_FlushRedirect` in `server/sv_send.c`, `"print\n%s"` | source, lab |
| status request | `status` | `SV_ConnectionlessPacket`, `strcmp(c,"status")` | source, lab |
| status header | `FF FF FF FF` + `print\n` | `SVC_Status`, `"print\n%s"` | source, lab |
| player line | `%i %i "%s"` (frags, ping, name) | `SV_StatusString` | source |
| name, map, max keys | `hostname`, `mapname`, `maxclients` | server info cvars | lab |
| bad password | `Bad rcon_password.\n` | `SVC_RemoteCommand` | source, lab |
| no password | none, an empty password gives the bad password reply | `Rcon_Validate` returns 0 for an empty password | source, lab |
| line length | 1023 bytes for the whole line, a conservative bound | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound | source |
| packet text | `%` is kept: `echo 100% Jörg x` printed `100% J rg x`. A byte above 127 splits a word like a space, also inside quotes, because the quotes are lost first. | `server/sv_main.c` | lab |
| quoting | lost | arguments are joined with spaces from `Cmd_Argv(i)` | source, lab |
| flood limit | none found Both servers answered 30 of 30 `status` requests sent at once, and a second rcon 100 ms after another. | `server/sv_main.c` | source, lab |
| reply datagram | A `cvarlist` reply came as two datagrams, each with its own `print\n` header, the larger 1392 bytes. | `integration/quake_probe.py` | lab |
| unknown command | id's 3.20 prints `Unknown command "<name>"`. Yamagi Quake II sends an empty `print\n` reply. | `integration/quake_probe.py` | lab |

## QUAKEWORLD (id-Software/Quake)

| Field | Value | Source | State |
|---|---|---|---|
| oob prefix | `FF FF FF FF` | `QW/server/sv_main.c` | source, lab |
| reply header | `FF FF FF FF` + `n` | `SV_FlushRedirect` in `QW/server/sv_send.c` writes `A2C_PRINT` (`'n'` in `QW/client/protocol.h`) after the four `FF` bytes | source, lab |
| reply end | one NUL byte after the text, dropped by the client | `SV_FlushRedirect` sends `strlen(send)+1` bytes | source, lab |
| status request | `status` | `SV_ConnectionlessPacket` | source, lab |
| status header | same as reply header | `SVC_Status` redirects through `SV_BeginRedirect` | source, lab |
| player line | `%i %i %i %i "%s" "%s" %i %i` (userid, frags, time, ping, name, skin, top, bottom) | `SVC_Status` | source |
| name, map, max keys | `hostname`, `map`, `maxclients` | server info | lab |
| bad password | `Bad rcon_password.\n` | `SVC_RemoteCommand` | source, lab |
| no password | none | `Rcon_Validate` returns 0 for an empty password | source, lab |
| line length | 1023 bytes for the whole line, a conservative bound | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound | source |
| quoting | lost | arguments are joined with spaces | source, lab |
| flood limit | none found for rcon or status in id's 2.30. MVDSV limits rcon, see "rcon limit" below. Both servers answered 30 of 30 `status` requests sent at once, and a second rcon 100 ms after another. | `QW/server/sv_main.c` | source, lab |
| packet text | `%` is kept. id's 2.30 splits a word at a byte above 127: `echo Jörg x` printed `J rg x`. MVDSV keeps the byte. | `integration/quake_probe.py` | lab |
| reply datagram | MVDSV sent `cvarlist` as three datagrams of at most 1340 bytes, each with its own header and NUL. id's 2.30 has no command with output that long. | `integration/quake_probe.py` | lab |

## MVDSV (QW-Group/mvdsv)

MVDSV follows QUAKEWORLD except for the password and the rcon limit.
The dialect `MVDSV`, used by `Game::QuakeWorldMvdsv`, sends the hashed form.
Read in `src/sv_main.c` on branch `master` on 2026-12-22, and probed on MVDSV 1.11.
The rcon limit was probed on 2026-12-22 on the Debian 13 package of MVDSV 1.11, once with `sv_crypt_rcon 0` and once with its defaults.
The password was probed on 2026-12-23 on the same package with its defaults.

| Field | Value | Source | State |
|---|---|---|---|
| `sv_crypt_rcon` | 1 by default. The server then refuses the plain password with `Bad rcon_password.\n`. `Game::QuakeWorldMvdsv` sends the hashed form. With `sv_crypt_rcon 0` MVDSV takes the plain password of `Game::QuakeWorld` and refuses the hashed form. | `Rcon_Validate`, cvar `sv_crypt_rcon` | source, lab |
| hashed form | `rcon <digest><time> <command>`. `<time>` is the sender's Unix time as 8 bytes, low byte first, each as two hex digits. `<digest>` is the SHA-1 of `rcon <password><time> ` followed by each command word and a space, as 40 upper-case hex digits. The same digest in lower case was refused. | `Rcon_Validate`, `SHA1_Final` in `src/sha1.c` | source, lab |
| password | the server hashes the whole `rcon_password`, so gcon takes every password of single-byte characters with `Game::QuakeWorldMvdsv` and hashes it as Latin-1. Each of these, set in quotes in `server.cfg`, was accepted in the hashed form: `my pass`, `x` with a space before and after it, `50%`, `a//b`, `J\xf6rg` and `a\xffb`. `mypass` was refused against `my pass`. `make quake` passed with `my pass`. With `Jörg` saved as UTF-8 in `server.cfg`, gcon's `Jörg` was refused and `JÃ¶rg` was accepted. gcon also takes control characters in this password. `a\tb` with a tab was accepted from the probe and from gcon. A `"`, a line break or a NUL cannot be written inside a quoted value, so they were not probed. gcon takes them, and the server answers for a password it does not hold. | `Rcon_Validate`. Probe `hashed_password` in `integration/quake_probe.py` | source, lab |
| time window | the time may differ from the server's by `sv_timestamplen` seconds, 60 by default. A time 120 s old was refused. | `Rcon_Validate` | source, lab |
| rcon limit | half of `sv_rconlim` requests per window of one second from all senders together, 5 with the default of 10. The first request after a window starts the next one. A request counts twice, once per password it is checked against, unless it carries the master password. A request with a wrong password counts too. A request above the limit is refused like a wrong password. Of 8 requests sent at once 5 ran and 3 were refused, and one request 1.2 s later ran. After 3 requests with a wrong password, 2 of 3 with the right one ran. Both forms of the password gave the same counts. | `rcon_bandlim`, called from `Rcon_Validate`, which `SVC_RemoteCommand` calls with `master_rcon_password` and then with `rcon_password`. Probe `rconlim` in `integration/quake_probe.py` | source, lab |
| refusal | gcon reports it as `Error::Auth` and does not latch, for `Game::QuakeWorld` and `Game::QuakeWorldMvdsv`. The next command asks the server again. A wrong password, the rcon limit and a time outside the window get the same reply, and the last two can end without a new password. | `Rcon_Validate` | source, lab |
| argument limit | 80 arguments, two of them `rcon` and the digest. Later words are not hashed, so gcon refuses a command of more than 78 words. 78 words were accepted and 79 refused. | `MAX_ARGS` in `src/cmd.h`, `Cmd_TokenizeStringEx` | source, lab |
| words | a word that starts with `"` runs to the next quote, and a word that starts with `//` ends the line. gcon hashes the command split at spaces, so it refuses both. `echo http://x a//b a/*b c"d` was accepted, `echo a //b c` and `echo a "b c" d` were refused like a wrong password. `;`, `$` and extra spaces changed nothing. | `COM_Parse` in `src/common.c` | source, lab |
| byte 0xFF | `echo a\xffb c` was refused like a wrong password, so gcon refuses a command with `ÿ` | `integration/quake_probe.py` | lab |
| line length | a hashed command line of 1023 bytes was accepted and run | `integration/quake_probe.py` | lab |
| changing it | `sv_crypt_rcon` and `sv_timestamplen` cannot be set through rcon with `rcon_password` | `SVC_RemoteCommand` | source |

## Real Quake 2 and QuakeWorld servers

`make quake` passed against all five on 2026-12-22.
All five ran on Linux.

| Server | Version | Game | Map |
|---|---|---|---|
| Yamagi Quake II, Debian 13 package | `8.50 x86_64 Apr  6 2025 Linux` | `Quake2` | `q2dm1` |
| id Software's Quake 2 | `3.20 i386 Oct 14 1998 Linux` | `Quake2` | `q2dm1` |
| id Software's `qwsv` | `2.30` | `QuakeWorld` | `dm4` |
| MVDSV, Debian 13 package, `sv_crypt_rcon 0` | `MVDSV 1.11` | `QuakeWorld` | `dm4` |
| MVDSV, Debian 13 package, defaults | `MVDSV 1.11` | `QuakeWorldMvdsv` | `dm4` |

Each MVDSV server fails the three tests that send a command when run as the other game, with a wrong-password error.

Not probed: the player lines, because neither game has bots and no player joined, and the 1023-byte line length.

## Pacing

All Quake 3 dialect games, including Jedi Outcast and Jedi Academy, use a pacing of 1000 ms because of the ioquake3 limit above.
Medal of Honor Allied Assault also uses 1000 ms, because no source was read for it.
Quake 2 and QuakeWorld use 600 ms.

## Unverified leads

- Engines before Quake 3 1.32 (Elite Force, possibly Medal of Honor Allied Assault and Soldier of Fortune II) may rebuild the command from its tokens. That would make `Quoting::Kept` unsafe for them, so gcon treats their quotes as lost.
- Later Call of Duty titles may answer a wrong password with `Invalid password.`.
