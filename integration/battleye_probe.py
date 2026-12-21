# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
"""Raw probes of a BattlEye RCon server, without gcon.

They are the source of the facts labelled `lab` in docs/battleye.md.
Run them only against a server of your own: they send wrong passwords,
fill the server's RCon sessions and write `say` lines to every player.

usage: PW=<RConPassword> python3 battleye_probe.py <host> <port> [probe ...]

Without a probe name every probe runs, which takes about five minutes.
"""
import os
import select
import socket
import struct
import sys
import time
import zlib

HOST, PORT = sys.argv[1], int(sys.argv[2])
WANTED = set(sys.argv[3:])
PASSWORD = os.environ["PW"].encode()
START = time.time()

LOGIN, COMMAND, MESSAGE = b"\x00", b"\x01", b"\x02"


def packet(payload):
    body = b"\xff" + payload
    return b"BE" + struct.pack("<I", zlib.crc32(body)) + body


def shown(payload):
    if len(payload) > 60:
        return f"{payload[:60]!r}... ({len(payload)} bytes)"
    return repr(payload)


class Session:
    """One UDP socket to the server. Prints every payload it receives."""

    def __init__(self, ack=True):
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.connect((HOST, PORT))
        self.ack = ack

    def send(self, payload):
        self.socket.send(packet(payload))

    def recv(self, wait, quiet=False):
        """The payloads of the next `wait` seconds. Acknowledges messages if `ack` is set."""
        payloads, end = [], time.time() + wait
        while True:
            left = end - time.time()
            if left <= 0:
                return payloads
            self.socket.settimeout(left)
            try:
                payload = self.socket.recv(65535)[7:]
            except socket.timeout:
                return payloads
            if not quiet:
                print(f"   {time.time() - START:7.2f} <- {shown(payload)}")
            if payload[:1] == MESSAGE and self.ack:
                self.send(MESSAGE + payload[1:2])
            payloads.append(payload)

    def login(self, password=PASSWORD, wait=1.0):
        self.send(LOGIN + password)
        return self.recv(wait)

    def command(self, seq, text, wait=1.5):
        self.send(COMMAND + bytes([seq]) + text)
        return self.recv(wait)


def probe(function):
    """Runs `function` now if its name was asked for, or if no name was given."""
    if not WANTED or function.__name__ in WANTED:
        print(f"\n=== {function.__name__}: {function.__doc__}")
        function()
    return function


@probe
def login():
    """the login answer and the message about the own login"""
    Session().login()


@probe
def before_login():
    """a command before the login"""
    Session().command(0, b"version")


@probe
def commands():
    """known, unknown and empty commands"""
    session = Session()
    session.login()
    texts = [b"version", b"players", b"foo", b"#foo", b"", b"bans", b"missions", b"commands", b"admins"]
    for seq, text in enumerate(texts):
        print(f"  {seq} {text!r}")
        for payload in session.command(seq, text):
            if payload[:1] == COMMAND and len(payload) > 62:
                print("   whole:", payload)


@probe
def order():
    """command numbers 0, 0 again, 5, 1, 2, 6"""
    session = Session()
    session.login()
    for seq in (0, 0, 5, 1, 2, 6):
        print(f"  number {seq}")
        session.command(seq, b"version")


@probe
def first_number():
    """a first command with number 7, then 8, 0, 1"""
    session = Session()
    session.login()
    for seq in (7, 8, 0, 1):
        print(f"  number {seq}")
        session.command(seq, b"version")


@probe
def wrong_password():
    """8 wrong passwords, then the right one on the same socket and on a new one"""
    session = Session()
    for attempt in range(8):
        print(f"  wrong {attempt}")
        session.login(b"wrong-password", 0.7)
    print("  right, same socket")
    session.login()
    session.command(0, b"version")
    print("  right, new socket")
    other = Session()
    other.login()
    other.command(0, b"version")


@probe
def second_login():
    """say, a second login on the same socket, then two more says: which numbers follow"""
    session = Session()
    session.login()
    print("  say one, number 0")
    session.command(0, b"say -1 one")
    print("  second login")
    session.login()
    print("  number 1")
    session.command(1, b"version")
    print("  say two, number 0")
    session.command(0, b"say -1 two")
    print("  say three, number 1")
    session.command(1, b"say -1 three")


@probe
def login_twice():
    """what gcon sends when the first answer is late: the login packet twice, 1 s apart, then commands"""
    session = Session()
    session.send(LOGIN + PASSWORD)
    time.sleep(1.0)
    session.send(LOGIN + PASSWORD)
    session.recv(1.5)
    print("  number 0")
    session.command(0, b"version", 6)
    print("  number 1, 6 s later")
    session.command(1, b"version", 3)


@probe
def no_acknowledgement():
    """a message that is never acknowledged, then a command"""
    session = Session(ack=False)
    session.login(wait=14)
    print("  command after the resends")
    session.command(0, b"version", 3)


@probe
def length():
    """say with 1391, 1392 and 1500 bytes of command text"""
    session = Session()
    session.login()
    for seq, size in enumerate((1391, 1392, 1500)):
        text = b"say -1 " + b"x" * (size - 7)
        print(f"  number {seq}: {len(text)} bytes")
        session.command(seq, text)
    for seq in (1, 2, 3):
        print(f"  number {seq}, short")
        session.command(seq, b"version")


@probe
def burst():
    """20 commands at once"""
    session = Session()
    session.login()
    for seq in range(20):
        session.send(COMMAND + bytes([seq]) + b"version")
    answered = [p[1] for p in session.recv(3, quiet=True) if p[:1] == COMMAND]
    print(f"  {len(answered)} answers, numbers {answered}")


@probe
def idle():
    """no packet but acknowledgements for 40 s and for 50 s, then a command"""
    for seconds in (40, 50):
        session = Session()
        session.login()
        session.recv(seconds)
        print(f"  after {seconds} s")
        session.command(0, b"version", 2)


@probe
def clients():
    """20 sessions, opened 0.4 s apart, every one acknowledging its messages"""
    # The sessions of the probes before this one take places until the server drops them.
    # This probe is the last one, because its own sessions would do the same to the next.
    time.sleep(46)
    sockets, logins, answers = [], {}, set()

    def pump(wait):
        end = time.time() + wait
        while (left := end - time.time()) > 0:
            for ready in select.select(sockets, [], [], left)[0]:
                payload = ready.recv(65535)[7:]
                if payload[:1] == MESSAGE:
                    ready.send(packet(MESSAGE + payload[1:2]))
                elif payload[:1] == LOGIN:
                    logins[ready] = payload
                elif payload[:1] == COMMAND:
                    answers.add(ready)

    for _ in range(20):
        new = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        new.connect((HOST, PORT))
        sockets.append(new)
        new.send(packet(LOGIN + PASSWORD))
        pump(0.4)
    print("  login answers:", [shown(logins.get(s, b"none")) for s in sockets])
    for each in sockets:
        each.send(packet(COMMAND + b"\x00version"))
    pump(3)
    print("  sessions that answer a command:", [i for i, s in enumerate(sockets) if s in answers])
