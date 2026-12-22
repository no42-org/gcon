# Source family

Counter-Strike: Source, Day of Defeat: Source, Team Fortress 2, Half-Life 2: Deathmatch, Garry's Mod, Left 4 Dead 2, Counter-Strike: Global Offensive, Counter-Strike 2 and other games on the Source engine (SRCDS).
RCON runs over TCP.
Status runs over A2S on UDP.
The facts were researched on 2026-12-20.
Each fact has a label that says where it comes from:

- `valve`: Valve wrote it. A post by Valve staff, Valve's public SDK 2013 code, or cvar help text.
- `wiki`: the Valve Developer Wiki. Valve hosts it, but the community edits it.
- `capture`: a published test log or bug report.
- `code`: open client code.
- `unverified`: inference, a single weak source, or no source.
- `lab`: probed with `integration/source_probe.py` on the servers listed under "Real Source servers".

The client accepts every variant of an `unverified` fact, or fails closed.

## Where the facts come from

- The engine is closed source. No leaked engine code was read.
- Valve's own public repository [ValveSoftware/source-sdk-2013](https://github.com/ValveSoftware/source-sdk-2013) is the one engine-side code reference.
  Files read: `src/tier1/commandbuffer.cpp`, `src/tier1/convar.cpp`, `src/public/tier1/convar.h`, `src/tier1/utlbuffer.cpp`.
  Whether each game's engine uses exactly this code is not known.
  CS2 is Source 2 and its code is not public.
- The RCON format comes from the wiki page [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), revision 384118 of 3 Feb 2024, and from Alfred Reynolds' 2004 post [Source RCON format](https://www.mail-archive.com/hlds_apps@list.valvesoftware.com/msg00614.html) to Valve's `hlds_apps` list.
- The A2S format comes from the wiki page [Server queries](https://developer.valvesoftware.com/wiki/Server_queries), revision 487032 of 12 Aug 2025.
- Most CS:S and CS2 packet detail comes from one test log, [kldzj/rcon `scripts/verify-servers/FINDINGS.md`](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md).
  It covers CS:S build 11003710 and CS2 1.42.0.1.
  It has one author, and nobody has repeated it.
  The tables call it FINDINGS.

What this page cannot promise:

- The engine source is closed, so no fact was read in Valve's server code.
- Most CS:S and CS2 detail rests on the one test log above.
- How CS:GO answers the end marker is not known. No capture was found.
- Only Half-Life 2: Deathmatch and Counter-Strike: Source were run on a real server, see "Real Source servers".
  The other seven games were not.

## RCON

| Fact | Value | Label | Source |
|---|---|---|---|
| Default port | TCP 27015, the game port. It follows `-port`. | wiki | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [Source Dedicated Server](https://developer.valvesoftware.com/wiki/Source_Dedicated_Server) |
| Packet | `size` i32, `id` i32, `type` i32, body, two NUL bytes. Little-endian, signed. `size` counts everything after itself, so it is body length + 10. | wiki, valve | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [Source RCON format](https://www.mail-archive.com/hlds_apps@list.valvesoftware.com/msg00614.html) |
| Types | 3 auth (to server), 2 command (to server), 2 auth response (from server), 0 response value (both ways) | wiki | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol) |
| Auth reply | Source 1 sends an empty response value, then the auth response. CS2 sends the auth response alone. | wiki, capture | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| Auth result | The auth response carries the request id on success and `-1` on failure. | wiki, valve | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [Source RCON format](https://www.mail-archive.com/hlds_apps@list.valvesoftware.com/msg00614.html) |
| Banned address | The connection is accepted and then closed after the auth packet, without a reply. | wiki, code | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), steam-condenser `rcon_auth` |
| Empty server password | Every auth request is refused. A 2008 TF2 log shows such attempts counted toward the ban. | wiki, capture | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [hlds_linux 2008](https://www.mail-archive.com/hlds_linux@list.valvesoftware.com/msg47060.html) |
| Ban rule, Source 1 | 5 failures in 30 s, or 10 in total, per IP (`sv_rcon_minfailures`, `sv_rcon_minfailuretime`, `sv_rcon_maxfailures`). `sv_rcon_banpenalty 0` is the default and probably means for good. | valve, unverified | [TF2 cvar list](https://developer.valvesoftware.com/wiki/List_of_Team_Fortress_2_console_commands_and_variables), [CS:S cvar list](https://developer.valvesoftware.com/wiki/List_of_Counter-Strike:_Source_console_commands_and_variables) |
| Ban rule, CS2 | From the 6th wrong password the server closes without an answer, until it restarts. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| Request size | TF2 and CS:S ban an address for a packet above 1024 bytes (`sv_rcon_maxpacketsize`, `sv_rcon_maxpacketbans 1`). CS2 banned at a `size` field above 1024. Whether Source 1 measures the `size` field or the whole packet is not known. The CS:S lab server closed the connection on a command packet of 2000 bytes after a good login and did not ban the address, with `sv_rcon_maxpacketbans 1`. | valve, capture, lab, unverified | [TF2 cvar list](https://developer.valvesoftware.com/wiki/List_of_Team_Fortress_2_console_commands_and_variables), [CS:S cvar list](https://developer.valvesoftware.com/wiki/List_of_Counter-Strike:_Source_console_commands_and_variables), [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| Command length | At most 510 bytes. A longer one is ignored. CS2 still answers it with an empty reply. | valve, capture | [source-sdk-2013](https://github.com/ValveSoftware/source-sdk-2013) `src/tier1/commandbuffer.cpp`, `src/public/tier1/convar.h`, [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| Command before auth | Answered with a failed auth response, by the sources. The two lab servers answered with an empty response value. It may count as a wrong password. | valve, capture, lab | [Source RCON format](https://www.mail-archive.com/hlds_apps@list.valvesoftware.com/msg00614.html) and its thread |
| Long reply, Source 1 | Several response packets with the command's id, bodies of uneven size up to about 4 KB. Nothing marks the last one. | wiki, capture | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| Long reply, CS2 | One packet of any size. `cvarlist` was 361,350 bytes. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| End marker, Source 1 | An empty response-value packet from the client is mirrored back, followed by a packet with the body `00 01 00 00`. Both carry the marker's id. | wiki, capture | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol), [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| End marker, CS2 | Answered with the `00 01 00 00` packet alone. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| End marker, CS:GO | Not known. | unverified | no capture found |
| CS2 ids | Everything that reaches the server within one server frame is answered under the id of the last packet. With one packet in flight the ids are right. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| CS2 stale output | After another RCON client disconnects, CS2 can send the previous output again under the next id. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| No output | The server sends one empty response value. | capture | [FINDINGS](https://github.com/kldzj/rcon/blob/HEAD/scripts/verify-servers/FINDINGS.md) |
| `changelevel` | TF2 sent one empty reply and then never answered the marker. Another report saw the connection closed. | capture | [steam-condenser #221](https://github.com/koraktor/steam-condenser/issues/221), [steam-condenser #270](https://github.com/koraktor/steam-condenser/issues/270) |
| `rcon_password` change | The server drops every authenticated connection. | wiki | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol) |
| Line rules | `;` outside quotes splits commands. A line break ends the command even inside quotes. `//` outside quotes starts a comment. There is no escape character. | valve | [source-sdk-2013](https://github.com/ValveSoftware/source-sdk-2013) `src/tier1/commandbuffer.cpp`, `GetNextCommandLength` |
| Rate limit on commands | None documented. | unverified | [Source RCON Protocol](https://developer.valvesoftware.com/wiki/Source_RCON_Protocol) and the cvar lists are silent |
| Server log | Each command is logged with the sender's address. A wrong password is logged without the password. | capture | [hlds_linux 2008](https://www.mail-archive.com/hlds_linux@list.valvesoftware.com/msg47060.html), [forewing/csgo-rcon](https://pkg.go.dev/github.com/forewing/csgo-rcon) |
| `-usercon` | CS:GO and CS2 need it on the command line for RCON. | wiki, capture | [Command line options](https://developer.valvesoftware.com/wiki/Command_line_options), [CS:GO Dedicated Servers](https://developer.valvesoftware.com/wiki/Counter-Strike:_Global_Offensive/Dedicated_Servers), kldzj/rcon README |
| Text | Raw bytes, UTF-8 in practice. Whether a split can fall inside a character is not known. | capture, unverified | [steam-condenser #227](https://github.com/koraktor/steam-condenser/issues/227) |

## A2S

Status uses A2S on UDP 27015, as for GoldSrc.

| Fact | Value | Label | Source |
|---|---|---|---|
| Requests and replies | Info `T`, players `U`, challenge `A`, replies `I` and `D`. Since December 2020 any request may get a challenge. | wiki, valve | [Server queries](https://developer.valvesoftware.com/wiki/Server_queries), [Valve's Steam forum post, Dec 2020](https://steamcommunity.com/discussions/forum/14/2974028351344359625/) |
| Banned address | Queries are answered with `FF FF FF FF 6C` + `Banned by server`. | capture | [HLstatsX #211](https://github.com/NiDE-gg/hlstatsx-community-edition/issues/211) |
| CS:GO players | With `host_players_show 1`, the default, the reply holds one made-up entry: name `Max Players`, score equal to the player limit. With `host_players_show 0` the players query gets no answer. SourceTV does not answer it either. | valve, capture | [CS:GO cvar list](https://developer.valvesoftware.com/wiki/List_of_Counter-Strike:_Global_Offensive_console_commands_and_variables), [steam-condenser #275](https://github.com/koraktor/steam-condenser/issues/275), [Server queries](https://developer.valvesoftware.com/wiki/Server_queries) |
| Split packet | `FE FF FF FF`, id i32 (top bit: compressed), total u8, number u8 from 0, size i16, then the fragment. Joined, the fragments form a normal datagram. Some servers leave out its leading `FF FF FF FF`. Old Counter-Strike: Source (app 240) with protocol 7, and the apps 215, 17550 and 17700, send no `size` field, so gcon does not support their split replies. | wiki, code | [Server queries](https://developer.valvesoftware.com/wiki/Server_queries), python-a2s `a2s_sync.py` |
| Compression | bzip2, on engines from about 2006. TF2 was seen setting the bit on plain fragments. | wiki, capture | [Server queries](https://developer.valvesoftware.com/wiki/Server_queries), [python-valve #55](https://github.com/serverstf/python-valve/issues/55) |
| Rate limit | 3 queries per second per IP, averaged over 30 s (`sv_max_queries_sec`, `sv_max_queries_window`). CS:GO allows 10. | valve | [CS:S cvar list](https://developer.valvesoftware.com/wiki/List_of_Counter-Strike:_Source_console_commands_and_variables), [CS:GO cvar list](https://developer.valvesoftware.com/wiki/List_of_Counter-Strike:_Global_Offensive_console_commands_and_variables) |

## Decisions

These follow from the facts.
They describe the client as built.

| Decision | Why |
|---|---|
| One packet in flight. The client sends the password and waits. It sends the command and waits for the first reply packet. Only then it sends the end marker. | it costs one round trip more and keeps CS2's ids right. Source 1 answers in order, so it works there too |
| The reply ends at the first packet that carries the marker's id. Text is every response-value body with the command's id before it. | Source 1 marks no end of a long reply |
| A missing marker answer does not fail a command that answered. Once the first reply packet is in, a closed connection, a marker that cannot be sent, or the deadline returns the text so far as `Ok`, and the connection is dropped. | this is what `changelevel` does. The Quake family already returns output that a pause cuts |
| No reply packet at all is `Error::Timeout`, also when the server closes the connection | the command may have run |
| A connection is kept only when it is in step: the marker's `00 01 00 00` packet was read and no byte is left over. After the mirrored empty packet the client waits up to 100 ms for it. | a late packet can then never be read as the next reply |
| Before reuse the client checks the kept connection. A closed one, or one with unread bytes, is replaced, and the command still goes out once. | nothing was sent yet. The check cannot see a close that the runtime has not noticed yet. A command sent into such a connection is `Error::Timeout`, did not run, and is not sent again |
| The password is sent once per connection. Only an auth response with id `-1` latches the client. | a wrong password counts toward a ban |
| A server without a password latches the client too | it answers like a wrong password |
| A connection that closes after the password and before the auth response is `Error::Auth` without a latch. The next command tries again. | it can mean a ban, a CS2 lockout, or a server that is starting or stopping. A banned address is closed before the password is checked, and CS2 sends five `-1` answers, which latch, before it starts closing |
| A command is never sent on a connection that is not authenticated | a command before auth may count as a wrong password |
| The password is 1 to 1010 bytes without NUL. An empty password is `Error::Auth`. The command is 1 to 510 bytes without a control character. All of it is checked before anything is sent. | 1010 bytes keep the whole packet at 1024, whichever length the server measures. An empty command is refused, because only the two lab servers' answer to it is known |
| Ids count up from 1 per connection and wrap to 1. They are read as signed. | `-1` must read as the rejection |
| A packet whose `size` field is below 10 or above 1 MiB + 10 is `Error::Protocol`. So is a reply above 1 MiB. | CS2 sends long replies as one packet |
| While it waits for the auth response, the client skips every response value, whatever its id and body. Only an auth response decides. | Source 1 sends one before the verdict. Its id on a failed auth is in no capture, and only the two lab servers showed it. A strict check could turn a rejection into `Error::Protocol`, which does not latch, so the wrong password would be sent again. A skipped packet never becomes output and never authenticates |
| Unexpected packets fail closed. In a command exchange, a packet with an unknown id or type, or an auth response, is `Error::Protocol` and drops the connection. | a stray packet must not become output |
| Commands are paced 100 ms apart. Status queries wait 1500 ms after the previous send. | RCON has no documented command limit. Back-to-back status queries of 4 packets stay under 3 per second |
| Status is one A2S exchange of up to four packets, with 2 seconds and one attempt | as for GoldSrc |
| A server that answers the info query but not the players query gives a status with an empty player list, after the whole 2 seconds | CS:GO with `host_players_show 0` and SourceTV do not answer the players query |
| Compressed split replies are not supported. A joined payload with the compressed bit set and `BZh` at offset 8 is `Error::Protocol`. | the bit alone is not trusted, because TF2 sets it on plain fragments |
| A joined payload without the leading `FF FF FF FF` gets it added | both forms then parse |
| The CS:GO `Max Players` entry is removed when it is the only entry and its score equals the player limit | it is no player. The rule runs for every Source game. One real player alone on the server, named `Max Players` with a score equal to the player limit, is dropped too. |
| The CS2 stale-output case is documented, not handled | the client cannot tell it from a real answer |

## State of the games

Half-Life 2: Deathmatch and Counter-Strike: Source are `verified`: `make srcds` passes against the servers below.
The other seven Source games are `spec-checked`.
That means they were coded from Valve's wiki, Valve's public SDK and published captures, not from engine source.
No Source server runs in a container test.
`make srcds` runs the real-server test against a server you start yourself.

## Real Source servers

`make srcds` passed against both on 2026-12-22.
Both are Valve's dedicated servers for Linux, installed with an anonymous steamcmd login and started with `+sv_lan 1`.

| Server | Steam app | Build | Game | Map |
|---|---|---|---|---|
| Half-Life 2: Deathmatch | 232370 | 11345306 | `HalfLife2Deathmatch` | `dm_lockdown` |
| Counter-Strike: Source | 232330 | 11345315 | `CounterStrikeSource` | `de_dust2` |

`integration/source_probe.py` gave the same result on both, except where a row names one server.

| Fact | Result |
|---|---|
| Auth reply | an empty response value with the request id, then the auth response with the request id |
| Wrong password | an empty response value with the request id, then an auth response with id `-1` |
| Ban | CS:S answered four wrong passwords within 6 s and closed the connection on the fifth. After that it reset every new connection, also with the right password, and answered A2S requests with `FF FF FF FF 6C` + `Banned by server`. gcon reported `Error::Auth` for a command and for a status query. A server restart ended the ban. |
| Limits | `sv_rcon_minfailures 5`, `sv_rcon_minfailuretime 30`, `sv_rcon_maxfailures 10`, `sv_rcon_banpenalty 0`, `sv_rcon_maxpacketsize 1024`, `sv_rcon_maxpacketbans 1`, `sv_max_queries_sec 3.0`, `sv_max_queries_window 30` |
| Replies | `echo gcon` gives `gcon \n`. A cvar write and an empty command give an empty response value. An unknown command gives `Unknown command "<name>"\n`. |
| Long reply | `cvarlist` came as 51 packets on Half-Life 2: Deathmatch and 43 on CS:S, with bodies of 3717 to 4095 bytes, 205,314 bytes on Half-Life 2: Deathmatch and 173,257 on CS:S. The last line is `<n> total convars/concommands`. |
| End marker | mirrored as an empty response value, then a packet with the body `00 01 00 00`, both with the marker's id. The same without a command before it. |
| Several commands at once | ten commands sent in one write were answered in order, each with its own id |
| Command length | a body of 510 bytes ran. One of 511 or 1000 bytes was answered with `WARNING: Command too long... ignoring!` and the start of the command. |
| Command rate | 50 `echo` commands, each sent when the reply before it arrived, were all answered within 0.7 s |
| `rcon_password` change | setting the same value kept the connection. Setting another value closed it without a reply. |
| Line rules | `echo "a b" c` gives `a b c`, `echo a;echo b` runs two commands, `echo "a;b"` gives `a;b` |
| Text | outside quotes every byte above 127 becomes a word of its own: `echo Jörg` in UTF-8 gives `J`, `C3`, `B6rg` as three words. Inside quotes the bytes are kept. |
| Info reply | `I`, protocol 17, after one challenge. The first info request carries no challenge. |
| Players reply | `D` with no players, after one challenge |
| Query burst | 40 info requests sent at once were all answered |

Not probed: a status query with players on the server.
Half-Life 2: Deathmatch has no bots, and the bots of CS:S did not join the empty server.
Also not probed: `changelevel`, a server without `rcon_password`, split or compressed A2S replies, and every game but these two.

## Start a small server for `make srcds`

These steps were run on Debian 13 on 2026-12-22.
Half-Life 2: Deathmatch is the smallest Source dedicated server.
It is app 232370, installs with an anonymous steamcmd login, takes about 0.8 GB, and its server binary is 32-bit.
Sources: [Dedicated Servers List](https://developer.valvesoftware.com/wiki/Dedicated_Servers_List), [Source-1-Games #7057](https://github.com/ValveSoftware/Source-1-Games/issues/7057), [LinuxGSM hl2dmserver](https://linuxgsm.com/servers/hl2dmserver/).

Install the server with steamcmd:

```sh
steamcmd +force_install_dir "$HOME/hl2dm" +login anonymous +app_update 232370 validate +quit
```

Start it on the default port 27015 with an RCON password.
A 64-bit Linux host needs the 32-bit system libraries:

```sh
cd "$HOME/hl2dm"
./srcds_run -game hl2mp -ip 192.168.1.20 -port 27015 +map dm_lockdown +maxplayers 8 +rcon_password secret
```

- Give the server's own address with `-ip`.
  Without it the server binds RCON to the address of its host name, which is `127.0.1.1` on Debian, and RCON is not reachable from another machine.
- The 32-bit libraries on Debian are `lib32gcc-s1` and `lib32stdc++6`.
- The server looks for `~/.steam/sdk32/steamclient.so`. Link it to `linux32/steamclient.so` of steamcmd.
- The server reads its console from standard input. Keep the input open when you start it in the background.

Run the tests from the gcon checkout:

```sh
GCON_SRCDS_ADDRESS=192.168.1.20:27015 GCON_SRCDS_PASSWORD=secret GCON_SRCDS_GAME=HalfLife2Deathmatch make srcds
```

Set the password right before the first run.
The test sends it once, but a server counts every wrong password toward a ban.
