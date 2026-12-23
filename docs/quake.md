# Quake family

Quake 3 and the games on its engine, Quake 2 and QuakeWorld.
RCON and the status query run over UDP.
The games differ in a few values, and gcon keeps one dialect per set of values.

| Dialect | Games |
|---|---|
| [`QUAKE3`](#quake3-ioquakeioq3) | Quake 3, OpenArena, Urban Terror, Tremulous, Smokin' Guns, Return to Castle Wolfenstein, Enemy Territory, Call of Duty, Call of Duty United Offensive, other Quake 3 engine games |
| [`JEDI`](#jedi) | Jedi Academy, Jedi Outcast |
| [`EARLY_QUAKE3`](#early_quake3) | Elite Force, Soldier of Fortune 2 |
| [`MOHAA`](#mohaa) | Medal of Honor Allied Assault |
| [`QUAKE2`](#quake2-id-softwarequake-2) | Quake 2 |
| [`QUAKEWORLD`](#quakeworld-id-softwarequake) | QuakeWorld, `Game::QuakeWorld` |
| [`MVDSV`](#mvdsv-qw-groupmvdsv) | QuakeWorld on MVDSV, `Game::QuakeWorldMvdsv` |

## Labels

Each fact has a label that says where it comes from:

- `source`: the file was read in engine source while writing this page.
- `lab`: probed with `integration/quake_probe.py` on the servers under [Verified servers](#verified-servers).
- `unverified`: no source was read.

## Sources

- Engine source on GitHub.
  Paths are relative to the repository named in the heading.
- `integration/quake_probe.py`, run against the servers under [Verified servers](#verified-servers).

## QUAKE3 (ioquake/ioq3)

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| oob prefix | `FF FF FF FF` | | source, lab | `code/server/sv_main.c`, `NET_OutOfBandPrint` calls |
| reply header | `FF FF FF FF` + `print\n` | | source, lab | `SV_FlushRedirect` in `code/server/sv_main.c` |
| status request | `getstatus` | | source, lab | `SV_ConnectionlessPacket`, `Q_stricmp(c, "getstatus")` |
| status header | `FF FF FF FF` + `statusResponse\n` | | source, lab | `SVC_Status`, format `"statusResponse\n%s\n%s"` |
| player line | `%i %i "%s"` (score, ping, name) | | source, lab | `SVC_Status` |
| name, map, max keys | `sv_hostname`, `mapname`, `sv_maxclients` | Read in the `statusResponse` of all three servers. | lab | `integration/quake_probe.py` |
| bad password | `Bad rconpassword.\n` | | source, lab | `SVC_RemoteCommand` |
| no password | `No rconpassword set on the server.\n` | | source, lab | `SVC_RemoteCommand` |
| line length | 1023 bytes for the whole line `rcon <password> <command>` | | source | `SV_ConnectionlessPacket` reads the line with `MSG_ReadStringLine`, which stops at `MAX_STRING_CHARS - 1` in `code/qcommon/msg.c` |
| packet text, ioquake3 | `%` and bytes above 127 become `.`. | Both ioquake3 builds printed `J..rg x` for `echo Jörg x` and for `echo "Jörg" x`. | source, lab | `MSG_ReadStringLine` in `code/qcommon/msg.c` |
| packet text, id's 1.32b | Only `%` is rewritten. A byte above 127 stays in the line. `Cmd_TokenizeString` reads it as whitespace outside quotes, because it compares a signed `char` with `' '`. Inside quotes the byte is kept. | `echo Jörg x` printed `J rg x`. `echo "Jörg" x` printed `Jörg x`. | source, lab | `MSG_ReadStringLine` in `code/qcommon/msg.c` and `Cmd_TokenizeString` in `code/qcommon/cmd.c` of id-Software/Quake-III-Arena |
| quoting | kept | | source, lab | `SVC_RemoteCommand` steps through `Cmd_Cmd()` past `rcon` and the password and passes the rest unchanged to `Cmd_ExecuteString` |
| reply chunk | 1008 bytes | A `cvarlist` reply came as 5 or 6 datagrams, each with its own `print\n` header. The largest was 1017 bytes with the header. All arrived within one millisecond. | source, lab | `SV_OUTPUTBUF_LENGTH (1024 - 16)` |
| flood limit | per address: burst 10, one token per 1000 ms | The ioquake3 of 2013 answered 10 of 30 `getstatus` requests sent at once. The two older servers answered all 30. | source, lab | `SVC_RateLimitAddress( from, 10, 1000 )` in `SVC_Status`, `SVC_RemoteCommand` |
| status shares limit | yes, same per-address bucket as rcon | | source | `SVC_BucketForAddress` keys on the address only |
| bad password limit | global: burst 10, one token per 1000 ms | | source | `SVC_RateLimit( &bucket, 10, 1000 )` |
| rcon gap, older servers | id's 1.32b and the ioquake3 of 2009 drop an `rcon` datagram that follows another within 500 ms, from any address and socket, without a reply. | A second command 100 or 400 ms after the first got no answer. One 600 or 1100 ms after it did. The ioquake3 of 2013 answered all four. | lab | `integration/quake_probe.py` |

## QUAKE3 variants

| Engine | Finding | Label |
|---|---|---|
| id-Software/RTCW-MP `src/server/sv_main.c` | Same `statusResponse` and player line. Messages `Bad rconpassword.` and `No rconpassword set on the server.` Reply chunk is `256 - 16`. `SVC_RemoteCommand` drops any rcon that comes within 500 ms of the previous one, from any address (`time < lasttime + 500`). The 1000 ms pacing covers it. | source |
| id-Software/Enemy-Territory `src/server/sv_main.c` | Same as RTCW-MP, including the 500 ms rcon limit. | source |
| JACoders/OpenJK `codemp/server/sv_main.cpp` (Jedi Academy) | Same `statusResponse` and player line. `SVC_RemoteCommand` prints `No rconpassword set.\n`, which differs from the QUAKE3 value. Per-address limit is configurable with `sv_maxOOBRateIP`, default not read. | source |
| Jedi Outcast | No source read. Shares the JEDI dialect on the assumption that it matches Jedi Academy. | unverified |
| Call of Duty, United Offensive | No engine source. Assumed to follow stock Quake 3. | unverified |
| Elite Force, Soldier of Fortune 2 | No source read. They use [`EARLY_QUAKE3`](#early_quake3). | unverified |
| Urban Terror, Tremulous, Smokin' Guns | Not read. Assumed to follow ioquake3. | unverified |
| OpenArena | Not read. Assumed to follow ioquake3. `make integration` passes against a real server, see [Verified servers](#verified-servers). | unverified |

## JEDI

Equal to QUAKE3 except for the no-password reply.
Used by Jedi Academy and, unverified, Jedi Outcast.

| Fact | Value | Label | Source |
|---|---|---|---|
| no password | `No rconpassword set.\n` | source | OpenJK `codemp/server/sv_main.cpp`, `SVC_RemoteCommand` |

## EARLY_QUAKE3

Equal to QUAKE3 except for quoting.
Used by Elite Force and Soldier of Fortune 2.
No source was read.
Engines that branched off before Quake 3 1.32 may rebuild the command from its tokens.
That would make kept quotes unsafe, so gcon treats their quotes as lost.

| Fact | Value | Label |
|---|---|---|
| quoting | lost | unverified |

## MOHAA

No engine source.
Values come from third-party client behaviour (the `02` request and `01` reply prefix) and are not checked here.
Medal of Honor Allied Assault may also be an engine from before Quake 3 1.32, so its quotes count as lost too.

| Fact | Value | Label |
|---|---|---|
| oob prefix | `FF FF FF FF 02` | unverified |
| reply header | `FF FF FF FF 01` + `print\n` | unverified |
| status header | `FF FF FF FF 01` + `statusResponse\n` | unverified |
| quoting | lost | unverified |
| line length | 1023 bytes, assumed from QUAKE3. If the real limit is shorter, the server cuts the line and gcon still reports success. | unverified |
| other fields | as QUAKE3 | unverified |

## QUAKE2 (id-Software/Quake-2)

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| oob prefix | `FF FF FF FF` | | source, lab | `Netchan_OutOfBandPrint` in `server/sv_main.c` |
| reply header | `FF FF FF FF` + `print\n` | | source, lab | `SV_FlushRedirect` in `server/sv_send.c`, `"print\n%s"` |
| status request | `status` | | source, lab | `SV_ConnectionlessPacket`, `strcmp(c,"status")` |
| status header | `FF FF FF FF` + `print\n` | | source, lab | `SVC_Status`, `"print\n%s"` |
| player line | `%i %i "%s"` (frags, ping, name) | | source | `SV_StatusString` |
| name, map, max keys | `hostname`, `mapname`, `maxclients` | | lab | server info cvars |
| bad password | `Bad rcon_password.\n` | | source, lab | `SVC_RemoteCommand` |
| no password | none, an empty password gives the bad password reply | | source, lab | `Rcon_Validate` returns 0 for an empty password |
| line length | 1023 bytes for the whole line, a conservative bound | | source | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound |
| packet text | `%` is kept. A byte above 127 splits a word like a space, also inside quotes, because the quotes are lost first. | `echo 100% Jörg x` printed `100% J rg x`. | lab | `server/sv_main.c` |
| quoting | lost | | source, lab | arguments are joined with spaces from `Cmd_Argv(i)` |
| flood limit | none found | Both servers answered 30 of 30 `status` requests sent at once, and a second rcon 100 ms after another. | source, lab | `server/sv_main.c` |
| reply datagram | | A `cvarlist` reply came as two datagrams, each with its own `print\n` header, the larger 1392 bytes. | lab | `integration/quake_probe.py` |
| unknown command | | id's 3.20 prints `Unknown command "<name>"`. Yamagi Quake II sends an empty `print\n` reply. | lab | `integration/quake_probe.py` |

## QUAKEWORLD (id-Software/Quake)

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| oob prefix | `FF FF FF FF` | | source, lab | `QW/server/sv_main.c` |
| reply header | `FF FF FF FF` + `n` | | source, lab | `SV_FlushRedirect` in `QW/server/sv_send.c` writes `A2C_PRINT` (`'n'` in `QW/client/protocol.h`) after the four `FF` bytes |
| reply end | one NUL byte after the text, dropped by the client | | source, lab | `SV_FlushRedirect` sends `strlen(send)+1` bytes |
| status request | `status` | | source, lab | `SV_ConnectionlessPacket` |
| status header | same as reply header | | source, lab | `SVC_Status` redirects through `SV_BeginRedirect` |
| player line | `%i %i %i %i "%s" "%s" %i %i` (userid, frags, time, ping, name, skin, top, bottom) | | source | `SVC_Status` |
| name, map, max keys | `hostname`, `map`, `maxclients` | | lab | server info |
| bad password | `Bad rcon_password.\n` | | source, lab | `SVC_RemoteCommand` |
| no password | none | | source, lab | `Rcon_Validate` returns 0 for an empty password |
| line length | 1023 bytes for the whole line, a conservative bound | | source | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound |
| quoting | lost | | source, lab | arguments are joined with spaces |
| flood limit | none found for rcon or status in id's 2.30. MVDSV limits rcon, see [rcon limit](#mvdsv-qw-groupmvdsv). | Both servers answered 30 of 30 `status` requests sent at once, and a second rcon 100 ms after another. | source, lab | `QW/server/sv_main.c` |
| packet text | `%` is kept. id's 2.30 splits a word at a byte above 127. MVDSV keeps the byte. | On id's 2.30 `echo Jörg x` printed `J rg x`. | lab | `integration/quake_probe.py` |
| reply datagram | id's 2.30 has no command with output long enough to split. | MVDSV sent `cvarlist` as three datagrams of at most 1340 bytes, each with its own header and NUL. | lab | `integration/quake_probe.py` |

## MVDSV (QW-Group/mvdsv)

MVDSV follows QUAKEWORLD except for the password and the rcon limit.
The dialect `MVDSV`, used by `Game::QuakeWorldMvdsv`, sends the hashed form.

- Read in `src/sv_main.c` on branch `master` on 2026-12-22, and probed on MVDSV 1.11.
- The rcon limit was probed on 2026-12-22 on the Debian 13 package of MVDSV 1.11, once with `sv_crypt_rcon 0` and once with its defaults.
- The password was probed on 2026-12-23 on the same package with its defaults.

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| `sv_crypt_rcon` | 1 by default. The server then refuses the plain password with `Bad rcon_password.\n`. `Game::QuakeWorldMvdsv` sends the hashed form. With `sv_crypt_rcon 0` MVDSV takes the plain password of `Game::QuakeWorld` and refuses the hashed form. | | source, lab | `Rcon_Validate`, cvar `sv_crypt_rcon` |
| hashed form | `rcon <digest><time> <command>`. `<time>` is the sender's Unix time as 8 bytes, low byte first, each as two hex digits. `<digest>` is the SHA-1 of `rcon <password><time> ` followed by each command word and a space, as 40 upper-case hex digits. | The same digest in lower case was refused. | source, lab | `Rcon_Validate`, `SHA1_Final` in `src/sha1.c` |
| password | The server hashes the whole `rcon_password`. So gcon takes every password of single-byte characters with `Game::QuakeWorldMvdsv` and hashes it as Latin-1. gcon also takes control characters in this password. | See [Password probes](#password-probes). | source, lab | `Rcon_Validate`. Probe `hashed_password` in `integration/quake_probe.py` |
| time window | The time may differ from the server's by `sv_timestamplen` seconds, 60 by default. | A time 120 s old was refused. | source, lab | `Rcon_Validate` |
| rcon limit | Half of `sv_rconlim` requests per window of one second from all senders together, 5 with the default of 10. The first request after a window starts the next one. A request counts twice, once per password it is checked against, unless it carries the master password. A request with a wrong password counts too. A request above the limit is refused like a wrong password. | See [Rcon limit probes](#rcon-limit-probes). | source, lab | `rcon_bandlim`, called from `Rcon_Validate`, which `SVC_RemoteCommand` calls with `master_rcon_password` and then with `rcon_password`. Probe `rconlim` in `integration/quake_probe.py` |
| refusal | A wrong password, the rcon limit and a time outside the window get the same reply. The last two can end without a new password. So gcon reports `Error::Auth` and does not latch, for `Game::QuakeWorld` and `Game::QuakeWorldMvdsv`. The next command asks the server again. | | source, lab | `Rcon_Validate` |
| argument limit | 80 arguments, two of them `rcon` and the digest. Later words are not hashed, so gcon refuses a command of more than 78 words. | 78 words were accepted and 79 refused. | source, lab | `MAX_ARGS` in `src/cmd.h`, `Cmd_TokenizeStringEx` |
| words | A word that starts with `"` runs to the next quote, and a word that starts with `//` ends the line. gcon hashes the command split at spaces, so it refuses both. | `echo http://x a//b a/*b c"d` was accepted. `echo a //b c` and `echo a "b c" d` were refused like a wrong password. `;`, `$` and extra spaces changed nothing. | source, lab | `COM_Parse` in `src/common.c` |
| byte 0xFF | gcon refuses a command with `ÿ`. | `echo a\xffb c` was refused like a wrong password. | lab | `integration/quake_probe.py` |
| line length | | A hashed command line of 1023 bytes was accepted and run. | lab | `integration/quake_probe.py` |
| changing it | `sv_crypt_rcon` and `sv_timestamplen` cannot be set through rcon with `rcon_password`. | | source | `SVC_RemoteCommand` |

### Password probes

- Each of these, set in quotes in `server.cfg`, was accepted in the hashed form: `my pass`, `x` with a space before and after it, `50%`, `a//b`, `J\xf6rg` and `a\xffb`.
- `mypass` was refused against `my pass`.
- `make quake` passed with `my pass`.
- With `Jörg` saved as UTF-8 in `server.cfg`, gcon's `Jörg` was refused and `JÃ¶rg` was accepted.
- `a\tb` with a tab was accepted from the probe and from gcon.
- A `"`, a line break or a NUL cannot be written inside a quoted value, so they were not probed.
  gcon takes them, and the server answers for a password it does not hold.

### Rcon limit probes

- Of 8 requests sent at once 5 ran and 3 were refused, and one request 1.2 s later ran.
- After 3 requests with a wrong password, 2 of 3 with the right one ran.
- Both forms of the password gave the same counts.

## What gcon does

- All Quake 3 dialect games, including Jedi Outcast and Jedi Academy, are paced 1000 ms apart, because of the ioquake3 flood limit of one request per second.
  That also covers the 500 ms gap of the older servers for one client.
- The older gap counts every sender.
  Two programs that send within 500 ms of each other lose the second command, and gcon reports a timeout.
- Medal of Honor Allied Assault also uses 1000 ms, because no source was read for it.
- Quake 2 and QuakeWorld use 600 ms.

## Verified servers

All servers ran on Linux.

### OpenArena

`make integration` passes against the `openarena-server` package of Debian 13, started in Docker on the map `oa_dm1`.

### Quake 3

`make quake` passed against each of these on 2026-12-22, all with the map `q3dm17`.
The `lab` facts of the [QUAKE3](#quake3-ioquakeioq3) table were probed on them.

| Server | Version string |
|---|---|
| id Software's point release 1.32b | `Q3 1.32b linux-i386 Nov 14 2002` |
| ioquake3, build of 2009 | `ioq3 1.36 linux-x86_64 Apr 12 2009` |
| ioquake3, build of 2013 | `ioq3 1.36_GIT_bc2efc4-2013-12-17` |

The status query was read with two bots on the server.

### Quake 2 and QuakeWorld

`make quake` passed against all five on 2026-12-22.

| Server | Version | Game | Map |
|---|---|---|---|
| Yamagi Quake II, Debian 13 package | `8.50 x86_64 Apr  6 2025 Linux` | `Quake2` | `q2dm1` |
| id Software's Quake 2 | `3.20 i386 Oct 14 1998 Linux` | `Quake2` | `q2dm1` |
| id Software's `qwsv` | `2.30` | `QuakeWorld` | `dm4` |
| MVDSV, Debian 13 package, `sv_crypt_rcon 0` | `MVDSV 1.11` | `QuakeWorld` | `dm4` |
| MVDSV, Debian 13 package, defaults | `MVDSV 1.11` | `QuakeWorldMvdsv` | `dm4` |

Each MVDSV server fails the three tests that send a command when run as the other game, with a wrong-password error.

## Not verified

- Quake 3: the 1023-byte line length, the bad password limit, and a server with human players.
  The player lines came from bots, which report ping 0.
- Quake 2 and QuakeWorld: the player lines, because neither game has bots and no player joined, and the 1023-byte line length.
- Every row labelled `unverified` above.
- Later Call of Duty titles may answer a wrong password with `Invalid password.`.

## Set up a server for `make quake`

Use a server of your own.
On Quake 3 one test adds two bots and kicks every bot again.

### Quake 3

1. Put `pak0.pk3` of a bought Quake 3 into `baseq3`, and `pak1.pk3` to `pak8.pk3` of the 1.32 point release.
2. Start the server:

   ```sh
   ./ioq3ded.x86_64 +set dedicated 1 +set net_port 27960 +set rconpassword secret +map q3dm17
   ```

id's `q3ded` of 1.32b is a 32-bit program and stops when its standard input ends.
Keep the input open, for example with `tail -f /dev/null | ./q3ded ...`.

### Quake 2

1. Put `pak0.pak` of a bought Quake 2 into `baseq2`, and `pak1.pak` for the map `q2dm1`.
2. Start the server:

   ```sh
   q2ded +set port 27910 +set deathmatch 1 +set rcon_password secret +map q2dm1
   ```

### QuakeWorld

1. Put `pak0.pak` and `pak1.pak` of a bought Quake into `id1`, and `qwprogs.dat` into `qw`.
2. Put `rcon_password`, `hostname` and `map dm4` into `qw/server.cfg`.
   A QuakeWorld server splits a command line value at `-`.
3. To test MVDSV as `QuakeWorld`, also put `sv_crypt_rcon 0` into `qw/server.cfg`.
   As `QuakeWorldMvdsv` it runs with its defaults.
4. Start the server:

   ```sh
   mvdsv -port 27500
   ```

### Run id's old binaries on a current libc

id's `quake2` of 3.20 and `qwsv` of 2.30 copy overlapping buffers with `memcpy` and `strcpy`.
On a current libc `qwsv` then reads its `server.cfg` wrong, for example `rcon_password` as `Unknown command "rco"`.
A preloaded library that maps both to `memmove` fixes it.

### Run the tests

Run them from the gcon checkout:

```sh
GCON_QUAKE_GAME=Quake2 GCON_QUAKE_ADDRESS=192.168.1.20:27910 GCON_QUAKE_PASSWORD=secret make quake
```

`GCON_QUAKE_GAME` is `Quake3`, `Quake2`, `QuakeWorld` or `QuakeWorldMvdsv`, and `Quake3` without it.
`GCON_QUAKE_MAP` names a map other than `q3dm17`, `q2dm1` or `dm4`.
