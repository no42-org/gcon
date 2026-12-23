# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
"""Raw probes of a Source server (SRCDS), without gcon.

They are the source of the facts marked `lab` in docs/source.md.
Run them only against a server of your own: `ban` sends wrong passwords until
the server bans this address, `big_packet` sends a request the server may ban
for, `password_change` sets another rcon_password for a moment, and `flood`
runs into the query rate limit.

usage: PW=<rcon_password> python3 source_probe.py <host> <port> [probe ...]

Without a probe name every probe but `ban`, `big_packet` and `password_change` runs.
Those three run only by name.
"""
import os
import socket
import struct
import sys
import time

HOST, PORT = sys.argv[1], int(sys.argv[2])
WANTED = sys.argv[3:]
PASSWORD = os.environ["PW"].encode()
AUTH, COMMAND, RESPONSE = 3, 2, 0
BY_NAME_ONLY = ("ban", "big_packet", "password_change")


def shown(data, limit=90):
    if len(data) > limit:
        return f"{data[:limit]!r}... ({len(data)} bytes)"
    return f"{data!r} ({len(data)} bytes)"


class Rcon:
    """One TCP connection to the server. Prints every packet it receives."""

    def __init__(self):
        self.socket = socket.create_connection((HOST, PORT), timeout=3)
        self.buffer = b""

    def send(self, packet_id, packet_type, body):
        """Sends one packet. A connection the server has closed is printed, not raised."""
        payload = struct.pack("<ii", packet_id, packet_type) + body + b"\0\0"
        try:
            self.socket.sendall(struct.pack("<i", len(payload)) + payload)
        except OSError as error:
            print(f"   connection error: {error}")

    def packets(self, wait=1.0, quiet=False, first=False):
        """Every packet that arrives within `wait` seconds, as (id, type, body).
        With `first` it returns as soon as one packet is complete."""
        end, out = time.time() + wait, []
        while (left := end - time.time()) > 0 and not (first and out):
            self.socket.settimeout(left)
            try:
                chunk = self.socket.recv(65536)
            except socket.timeout:
                break
            except OSError as error:
                print(f"   connection error: {error}")
                break
            if not chunk:
                print("   the server closed the connection")
                break
            self.buffer += chunk
            while len(self.buffer) >= 4:
                (size,) = struct.unpack("<i", self.buffer[:4])
                if len(self.buffer) < 4 + size:
                    break
                packet_id, packet_type = struct.unpack("<ii", self.buffer[4:12])
                body = self.buffer[12 : 4 + size - 2]
                tail = self.buffer[4 + size - 2 : 4 + size]
                self.buffer = self.buffer[4 + size :]
                out.append((packet_id, packet_type, body))
                if not quiet:
                    print(f"   <- id {packet_id} type {packet_type} size {size} tail {tail!r} body {shown(body)}")
        return out

    def auth(self, password=PASSWORD, quiet=False):
        """Sends `password` and returns the reply packets.
        Ends the run when the server refuses `PW`: every probe would send it again,
        and the fifth wrong password bans this address."""
        self.send(1, AUTH, password)
        packets = self.packets(quiet=quiet)
        if password == PASSWORD and any(packet_id == -1 for packet_id, _, _ in packets):
            sys.exit("the server refused PW. Stopped, because every wrong password counts toward a ban.")
        return packets

    def command(self, packet_id, text, wait=1.0, quiet=False):
        self.send(packet_id, COMMAND, text)
        return self.packets(wait, quiet)


def query(with_challenge, wait=1.0, quiet=False):
    """Runs one A2S exchange from a new socket and returns its datagrams.
    `with_challenge` makes the request from a challenge. The first request carries FF FF FF FF."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.connect((HOST, PORT))
    sock.send(with_challenge(b"\xff\xff\xff\xff"))
    out, end = [], time.time() + wait
    while (left := end - time.time()) > 0:
        sock.settimeout(left)
        try:
            datagram = sock.recv(65535)
        except (socket.timeout, OSError):
            break
        if not quiet:
            print(f"   <- {shown(datagram, 160)}")
        out.append(datagram)
        if not datagram.startswith(b"\xff\xff\xff\xffA") or len(out) > 3:
            break
        sock.send(with_challenge(datagram[5:9]))
    return out


def info(challenge):
    # The first info request carries no challenge at all.
    return b"\xff\xff\xff\xffTSource Engine Query\0" + challenge.replace(b"\xff\xff\xff\xff", b"")


def players(challenge):
    return b"\xff\xff\xff\xffU" + challenge


def probe(function):
    name = function.__name__
    if name in WANTED or (not WANTED and name not in BY_NAME_ONLY):
        print(f"\n=== {name}: {function.__doc__}")
        function()
    return function


@probe
def auth():
    """the packets after a right password"""
    Rcon().auth()


@probe
def commands():
    """echo, a cvar read, a cvar write, an unknown command, an empty command"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    for packet_id, text in enumerate((b"echo gcon", b"sv_gravity", b"sv_gravity 800", b"gcon_no_such_command", b""), 10):
        print(f"  {text!r}")
        rcon.command(packet_id, text)


@probe
def long_output():
    """cvarlist: the reply packets, then an empty response value as end marker"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    rcon.send(20, COMMAND, b"cvarlist")
    rcon.send(21, RESPONSE, b"")
    packets = rcon.packets(wait=3.0, quiet=True)
    for packet_id, packet_type, body in packets:
        print(f"   <- id {packet_id} type {packet_type} body {len(body)} bytes, ends {body[-40:]!r}")
    text = b"".join(body for packet_id, _, body in packets if packet_id == 20)
    # CS2 can answer under the marker's id, and then no text has the command's id.
    last_line = (text.rstrip().splitlines() or [b""])[-1]
    print(f"   {len(text)} bytes in all, last line {last_line!r}")


@probe
def marker_alone():
    """an empty response value with no command before it"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    rcon.send(30, RESPONSE, b"")
    rcon.packets()


@probe
def pipelined():
    """ten echo commands sent at once on one connection"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    for n in range(10):
        rcon.send(40 + n, COMMAND, b"echo %d" % n)
    rcon.packets()


@probe
def command_length():
    """echo with a body of 510, 511 and 1000 bytes"""
    for length in (510, 511, 1000):
        rcon = Rcon()
        rcon.auth(quiet=True)
        print(f"  body of {length} bytes")
        rcon.command(50, b"echo " + b"a" * (length - 5))


@probe
def text():
    """echo with UTF-8 and with a byte that is not UTF-8"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    rcon.command(60, "echo J\u00f6rg \u20ac".encode())
    rcon.command(61, b"echo J\xf6rg")
    rcon.command(62, 'echo "J\u00f6rg \u20ac"'.encode())


@probe
def quoting():
    """echo with quotes and a semicolon"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    rcon.command(70, b'echo "a b" c')
    rcon.command(71, b"echo a;echo b")
    rcon.command(72, b'echo "a;b"')


@probe
def no_auth():
    """a command on a connection that never sent a password"""
    rcon = Rcon()
    rcon.command(80, b"echo gcon")


@probe
def status():
    """A2S info and players"""
    print("  info")
    query(info)
    print("  players")
    query(players)


@probe
def flood():
    """40 info requests at once: how many are answered"""
    sockets = []
    for _ in range(40):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.connect((HOST, PORT))
        sock.send(info(b""))
        sockets.append(sock)
    time.sleep(1.0)
    answered = 0
    for sock in sockets:
        sock.setblocking(False)
        try:
            sock.recv(65535)
            answered += 1
        except OSError:
            # Nothing to read or the port refused: this request got no answer, which is what the count measures.
            pass
    print(f"   {answered} of 40 answered")


@probe
def rcon_rate():
    """50 echo commands one after another: time and replies"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    start, replies = time.time(), 0
    for n in range(50):
        rcon.send(100 + n, COMMAND, b"echo %d" % n)
        replies += len(rcon.packets(quiet=True, first=True)[:1])
    print(f"   {replies} of 50 answered in {time.time() - start:.1f} s")


@probe
def password_change():
    """rcon_password set to the same value, then to another one and back"""
    # Quoted, because `;`, `//` and a byte above 127 split an unquoted value.
    old = b'rcon_password "' + PASSWORD + b'"'
    rcon = Rcon()
    rcon.auth(quiet=True)
    print("  the same value, then a command")
    rcon.command(90, old)
    rcon.command(91, b"echo after")
    print("  another value, then a command on the same connection")
    rcon.command(92, b"rcon_password gcon-probe-temporary")
    rcon.command(93, b"echo after")
    print("  a new connection with the new value, which sets the old one again")
    try:
        rcon = Rcon()
    except OSError as error:
        print(f"   connect failed: {error}")
        print("   the server may still have the rcon_password gcon-probe-temporary. Set the old one on its console")
        return
    rcon.auth(b"gcon-probe-temporary")
    rcon.command(94, old, quiet=True)


@probe
def big_packet():
    """a command packet of 2000 bytes. The server may ban this address"""
    rcon = Rcon()
    rcon.auth(quiet=True)
    rcon.command(95, b"echo " + b"a" * 1990)
    print("  a new connection afterwards")
    try:
        Rcon().auth()
    except OSError as error:
        print(f"   connect failed: {error}")


@probe
def ban():
    """wrong passwords until the server stops answering. Bans this address"""
    for attempt in range(1, 13):
        print(f"  attempt {attempt}")
        try:
            if not Rcon().auth(b"gcon-wrong-password"):
                break
        except OSError as error:
            print(f"   connect failed: {error}")
            break
        time.sleep(0.5)
    print("  the right password afterwards")
    try:
        Rcon().auth()
    except OSError as error:
        print(f"   connect failed: {error}")
