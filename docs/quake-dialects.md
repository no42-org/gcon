# Quake dialects

Every value below is read from engine source or marked `unverified`.
State `source` means the file was read while writing this page.
Paths are relative to the GitHub repository named in the heading.

## QUAKE3 (ioquake/ioq3)

| Field | Value | Source | State |
|---|---|---|---|
| oob prefix | `FF FF FF FF` | `code/server/sv_main.c`, `NET_OutOfBandPrint` calls | source |
| reply header | `FF FF FF FF` + `print\n` | `SV_FlushRedirect` in `code/server/sv_main.c` | source |
| status request | `getstatus` | `SV_ConnectionlessPacket`, `Q_stricmp(c, "getstatus")` | source |
| status header | `FF FF FF FF` + `statusResponse\n` | `SVC_Status`, format `"statusResponse\n%s\n%s"` | source |
| player line | `%i %i "%s"` (score, ping, name) | `SVC_Status` | source |
| name, map, max keys | `sv_hostname`, `mapname`, `sv_maxclients` | server info cvars | unverified |
| bad password | `Bad rconpassword.\n` | `SVC_RemoteCommand` | source |
| no password | `No rconpassword set on the server.\n` | `SVC_RemoteCommand` | source |
| line length | 1023 bytes for the whole line `rcon <password> <command>` | `SV_ConnectionlessPacket` reads the line with `MSG_ReadStringLine`, which stops at `MAX_STRING_CHARS - 1` in `code/qcommon/msg.c` | source |
| packet text | `%` and bytes above 127 become `.` | `MSG_ReadStringLine` in `code/qcommon/msg.c` | source |
| quoting | kept | `SVC_RemoteCommand` steps through `Cmd_Cmd()` past `rcon` and the password and passes the rest unchanged to `Cmd_ExecuteString` | source |
| reply chunk | 1008 bytes | `SV_OUTPUTBUF_LENGTH (1024 - 16)` | source |
| flood limit | per address: burst 10, one token per 1000 ms | `SVC_RateLimitAddress( from, 10, 1000 )` in `SVC_Status`, `SVC_RemoteCommand` | source |
| status shares limit | yes, same per-address bucket as rcon | `SVC_BucketForAddress` keys on the address only | source |
| bad password limit | global: burst 10, one token per 1000 ms | `SVC_RateLimit( &bucket, 10, 1000 )` | source |

The sustained limit of one request per second is stricter than one per 600 ms.
All Quake 3 dialect games use a pacing of 1000 ms.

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
| oob prefix | `FF FF FF FF` | `Netchan_OutOfBandPrint` in `server/sv_main.c` | source |
| reply header | `FF FF FF FF` + `print\n` | `SV_FlushRedirect` in `server/sv_send.c`, `"print\n%s"` | source |
| status request | `status` | `SV_ConnectionlessPacket`, `strcmp(c,"status")` | source |
| status header | `FF FF FF FF` + `print\n` | `SVC_Status`, `"print\n%s"` | source |
| player line | `%i %i "%s"` (frags, ping, name) | `SV_StatusString` | source |
| name, map, max keys | `hostname`, `mapname`, `maxclients` | server info cvars | unverified |
| bad password | `Bad rcon_password.\n` | `SVC_RemoteCommand` | source |
| no password | none, an empty password gives the bad password reply | `Rcon_Validate` returns 0 for an empty password | source |
| line length | 1023 bytes for the whole line, a conservative bound | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound | source |
| packet text | `%` is kept. No rewrite was found on the rcon path. | `server/sv_main.c` | unverified |
| quoting | lost | arguments are joined with spaces from `Cmd_Argv(i)` | source |
| flood limit | none found | `server/sv_main.c` | source |

## QUAKEWORLD (id-Software/Quake)

| Field | Value | Source | State |
|---|---|---|---|
| oob prefix | `FF FF FF FF` | `QW/server/sv_main.c` | source |
| reply header | `FF FF FF FF` + `n` | `SV_FlushRedirect` in `QW/server/sv_send.c` writes `A2C_PRINT` (`'n'` in `QW/client/protocol.h`) after the four `FF` bytes | source |
| reply end | one NUL byte after the text, dropped by the client | `SV_FlushRedirect` sends `strlen(send)+1` bytes | source |
| status request | `status` | `SV_ConnectionlessPacket` | source |
| status header | same as reply header | `SVC_Status` redirects through `SV_BeginRedirect` | source |
| player line | `%i %i %i %i "%s" "%s" %i %i` (userid, frags, time, ping, name, skin, top, bottom) | `SVC_Status` | source |
| name, map, max keys | `hostname`, `map`, `maxclients` | server info | unverified |
| bad password | `Bad rcon_password.\n` | `SVC_RemoteCommand` | source |
| no password | none | `Rcon_Validate` returns 0 for an empty password | source |
| line length | 1023 bytes for the whole line, a conservative bound | `SVC_RemoteCommand` joins the command into `char remaining[1024]` with `strcat` and no bound | source |
| quoting | lost | arguments are joined with spaces | source |
| flood limit | none found for rcon or status | `QW/server/sv_main.c` | source |

## Pacing

All Quake 3 dialect games, including Jedi Outcast and Jedi Academy, use a pacing of 1000 ms because of the ioquake3 limit above.
Medal of Honor Allied Assault also uses 1000 ms, because no source was read for it.
Quake 2 and QuakeWorld use 600 ms.

## Unverified leads

- Engines before Quake 3 1.32 (Elite Force, possibly Medal of Honor Allied Assault and Soldier of Fortune II) may rebuild the command from its tokens. That would make `Quoting::Kept` unsafe for them, so gcon treats their quotes as lost.
- Later Call of Duty titles may answer a wrong password with `Invalid password.`.
