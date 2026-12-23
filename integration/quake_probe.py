# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
"""Raw probes of a Quake 3, Quake 2 or QuakeWorld server, without gcon.

They are the source of the facts marked `lab` in docs/quake.md.
Run them only against a server of your own: `flood` runs into its rate limit,
`rconlim` makes an MVDSV server refuse every rcon sender for a second,
and `no_password` clears the rcon password until the server restarts.

usage: PW=<rcon password> python3 quake_probe.py <quake3|quake2|quakeworld> <host> <port> [probe ...]

Without a probe name every probe but `no_password`, `rconlim` and `hashed_password` runs.
Those three run only by name.
`hashed_password` takes a PW with spaces or any byte, which the shell passes as `PW=$'J\xf6rg'`.
The other probes put PW on the request line, so they need a PW of one plain word.
"""
import hashlib
import os
import socket
import struct
import sys
import time

# What differs between the dialects: the status request, a command with long output,
# and the names of the password and host name variables.
# MVDSV knows `cvarlist`. id's QuakeWorld server 2.30 has no command with long output.
STATUS, LONG_COMMAND, PASSWORD_CVAR, HOSTNAME_CVAR = {
    "quake3": (b"getstatus", b"cvarlist", b"rconpassword", b"sv_hostname"),
    "quake2": (b"status", b"cvarlist", b"rcon_password", b"hostname"),
    "quakeworld": (b"status", b"cvarlist", b"rcon_password", b"hostname"),
}[sys.argv[1]]
HOST, PORT = sys.argv[2], int(sys.argv[3])
WANTED = sys.argv[4:]
# The raw bytes of PW. `os.environb` would give them too, but Windows has none.
PASSWORD = os.fsencode(os.environ["PW"])
# Probes that change the server for other senders, or need a PW the others cannot send.
BY_NAME_ONLY = ("no_password", "rconlim", "hashed_password")
START = time.time()
OOB = b"\xff\xff\xff\xff"


def shown(datagram, limit=110):
    if len(datagram) > limit:
        return f"{datagram[:limit]!r}... ({len(datagram)} bytes)"
    return f"{datagram!r} ({len(datagram)} bytes)"


def exchange(request, wait=1.5, quiet=False):
    """Sends `request` from a new socket and returns the datagrams of the next `wait` seconds."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.connect((HOST, PORT))
    sock.send(OOB + request)
    sent, datagrams, end = time.time(), [], time.time() + wait
    while (left := end - time.time()) > 0:
        sock.settimeout(left)
        try:
            datagram = sock.recv(65535)
        except socket.timeout:
            break
        if not quiet:
            print(f"   +{time.time() - sent:5.3f} s <- {shown(datagram)}")
        datagrams.append((time.time() - sent, datagram))
    return datagrams


def rcon(command, password=PASSWORD, **kwargs):
    return exchange(b"rcon " + password + b" " + command, **kwargs)


def hashed(command, at, digest_case=str.upper):
    """The request MVDSV takes with sv_crypt_rcon 1, for `command` sent at the Unix time `at`."""
    # Eight bytes of time, low byte first, each as two hex digits.
    stamp = struct.pack("<q", int(at)).hex().upper().encode()
    text = b"rcon " + PASSWORD + stamp + b" " + b"".join(word + b" " for word in command.split())
    digest = digest_case(hashlib.sha1(text).hexdigest()).encode()
    return b"rcon " + digest + stamp + b" " + command


def burst(requests, wait=0.5):
    """Sends `requests` back to back, each from a new socket.

    Returns the first datagram each one got within `wait` seconds of the last send,
    in send order, or None.
    """
    socks = []
    for _ in requests:
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.connect((HOST, PORT))
        socks.append(sock)
    start = time.time()
    for sock, request in zip(socks, requests):
        sock.send(OOB + request)
    end = time.time()
    print(f"  {len(requests)} requests sent within {(end - start) * 1000:.1f} ms")
    replies = []
    for sock in socks:
        sock.settimeout(max(end + wait - time.time(), 0.001))
        try:
            replies.append(sock.recv(65535))
        except OSError:
            # No answer in time, or the port is closed.
            replies.append(None)
        sock.close()
    return replies


def probe(function):
    """Runs `function` now if its name was asked for, or by default if it does not run only by name."""
    name = function.__name__
    if name in WANTED or (not WANTED and name not in BY_NAME_ONLY):
        print(f"\n=== {name}: {function.__doc__}")
        function()
    return function


@probe
def commands():
    """echo, an unknown command, a command without output, quotes, a comment, `%` and non-ASCII bytes"""
    for command in (b"echo gcon", b"gcon_no_such_command", b"wait", HOSTNAME_CVAR, b'echo "a;b" // c', b"echo 100% J\xc3\xb6rg x", b'echo "J\xc3\xb6rg" x'):
        print(f"  {command!r}")
        rcon(command)
        time.sleep(1.1)


@probe
def long_output():
    """a command with long output: the number of datagrams, their sizes and the gaps between them"""
    datagrams = rcon(LONG_COMMAND, wait=3.0, quiet=True)
    print("  datagrams:", len(datagrams))
    print("  sizes:", [len(d) for _, d in datagrams])
    print("  arrival in ms:", [round(at * 1000) for at, _ in datagrams])
    print("  first bytes:", sorted({d[:10] for _, d in datagrams}))
    if datagrams:
        print("  end of the text:", datagrams[-1][1][-70:])


@probe
def passwords():
    """a wrong password and an empty one"""
    rcon(b"echo gcon", password=b"wrong-password")
    time.sleep(1.1)
    exchange(b"rcon")
    time.sleep(1.1)


@probe
def status():
    """the status request, and getinfo, which only Quake 3 answers"""
    exchange(STATUS)
    time.sleep(1.1)
    exchange(b"getinfo gcon")
    time.sleep(1.1)


@probe
def flood():
    """30 status requests at once from one address, on a new socket each"""
    time.sleep(12)
    socks = []
    for _ in range(30):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.connect((HOST, PORT))
        sock.send(OOB + STATUS)
        socks.append(sock)
    time.sleep(1.0)
    answered = 0
    for sock in socks:
        sock.setblocking(False)
        try:
            sock.recv(65535)
            answered += 1
        except BlockingIOError:
            # No datagram waiting: the server dropped this request, which is what the count measures.
            pass
    print(f"  answered: {answered} of 30")


@probe
def rcon_gap():
    """two rcon commands from two sockets, 100, 400, 600 and 1100 ms apart: is the second answered"""
    for gap in (0.1, 0.4, 0.6, 1.1):
        time.sleep(2.0)
        first = rcon(b"echo first", wait=gap, quiet=True)
        second = rcon(b"echo second", wait=1.0, quiet=True)
        print(f"  {round(gap * 1000)} ms apart: first answered {bool(first)}, second answered {bool(second)}")


@probe
def players():
    """Quake 3 only: the status reply with two bots on the server, the player lines"""
    if sys.argv[1] != "quake3":
        print("  skipped: only Quake 3 has bots built in")
        return
    for bot in (b"sarge", b"grunt"):
        rcon(b"addbot " + bot + b" 1", quiet=True)
        time.sleep(1.5)
    time.sleep(3.0)
    for _, datagram in exchange(STATUS, quiet=True):
        print("  player lines:", datagram.split(b"\n")[2:])
    time.sleep(1.1)
    rcon(b"kick allbots", quiet=True)
    time.sleep(1.1)


@probe
def no_password():
    """the reply of a server without rconpassword. Clears the password: restart the server afterwards"""
    rcon(PASSWORD_CVAR + b' ""', quiet=True)
    time.sleep(1.1)
    rcon(b"echo gcon")
    time.sleep(1.1)
    exchange(b"rcon")


@probe
def crypt_rcon():
    """MVDSV with sv_crypt_rcon 1: the plain password, its SHA-1 form, a lower-case digest, a stale time, odd commands"""
    print("  plain password")
    rcon(b"echo gcon")
    time.sleep(1.1)
    print("  SHA-1 of the line with the time of now")
    exchange(hashed(b"echo gcon", time.time()))
    time.sleep(1.1)
    print("  the same with the digest in lower case")
    exchange(hashed(b"echo gcon", time.time(), digest_case=str.lower))
    time.sleep(1.1)
    print("  SHA-1 of the line with a time 120 s ago")
    exchange(hashed(b"echo gcon", time.time() - 120))

    time.sleep(1.1)
    print("  commands whose words the server may read differently, each hashed as split at spaces")
    for command in (
        b'echo http://x a//b a/*b c"d',
        b"echo a //b c",
        b'echo a "b c" d',
        b" echo  a;b $x ",
        b"echo a\xffb c",
        b"echo " + b" ".join([b"a"] * 77),
        b"echo " + b" ".join([b"a"] * 78),
        b"echo " + b"a" * (1023 - 62 - 5),
    ):
        exchange(hashed(command, time.time()))
        time.sleep(0.3)


@probe
def hashed_password():
    """MVDSV with sv_crypt_rcon 1: one hashed echo. Shows whether the server holds PW byte for byte. PW may hold spaces and any byte"""
    print("  password bytes:", PASSWORD)
    exchange(hashed(b"echo gcon", time.time()))


@probe
def rconlim():
    """MVDSV's sv_rconlim: 8 requests at once, one after a pause, then 3 wrong passwords before 3 right ones. Other senders are refused for a second"""
    def outcome(reply):
        if reply is None:
            return "silent"
        if b"Bad rcon_password" in reply:
            return "refused"
        return "ran" if b"gcon" in reply else f"other {shown(reply, 40)}"

    def report(labels, replies):
        outcomes = [outcome(reply) for reply in replies]
        for number, (label, result) in enumerate(zip(labels, outcomes), 1):
            print(f"   {number}: {label} password, {result}")
        print("  " + ", ".join(f"{name} {outcomes.count(name)}" for name in ("ran", "refused", "silent")))
        return outcomes

    plain = b"rcon " + PASSWORD + b" echo gcon"
    wrong = b"rcon wrong-password echo gcon"

    # MVDSV counts per window of one second, which the first request after it starts.
    # Each pause lets the window end.
    time.sleep(1.2)
    use_hash = outcome(burst([plain])[0]) == "refused"
    print("  form of the right password:", "hashed" if use_hash else "plain")

    def right():
        return hashed(b"echo gcon", time.time()) if use_hash else plain

    time.sleep(1.2)
    print("  8 requests with the right password")
    if "ran" not in report(["right"] * 8, burst([right() for _ in range(8)])):
        print("  nothing ran in either form: check PW, the port and the clock")
        return
    time.sleep(1.2)
    print("  1 request after the pause")
    report(["right"], burst([right()]))
    time.sleep(1.2)
    print("  3 requests with a wrong password, then 3 with the right one")
    report(["wrong"] * 3 + ["right"] * 3, burst([wrong] * 3 + [right() for _ in range(3)]))
