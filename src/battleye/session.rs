/*
 * Copyright 2026 Ronny Trommer <ronny@no42.org>
 * SPDX-License-Identifier: MIT
 */

//! The task that owns one BattlEye session.
//!
//! The task is the only code that sends or reads on the session's socket.
//! Commands reach it as jobs on a channel, and pushed lines leave it on a broadcast channel.

use super::packet::{self, Packet, Parts};
use crate::net::{Network, Socket};
use crate::protocol::{Reply, Request};
use crate::reply::{deadline_at, recv_by};
use crate::text::decode_utf8;
use crate::{Error, Event};
use std::future::{Future, pending, poll_fn};
use std::io::ErrorKind;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout_at};

/// One login attempt: name lookup, login packet and answer.
const LOGIN_WAIT: Duration = Duration::from_secs(2);
/// The gap between the starts of two login attempts while no session is up.
const LOGIN_RETRY: Duration = Duration::from_secs(5);
/// Silence after the last command packet before a keep-alive.
const KEEPALIVE: Duration = Duration::from_secs(30);
/// The wait for the answer to one keep-alive send.
const KEEPALIVE_WAIT: Duration = Duration::from_secs(2);
/// Sends of one keep-alive before the session counts as lost.
const KEEPALIVE_SENDS: usize = 3;
/// The lines one event stream holds.
const EVENT_BUFFER: usize = 1024;

/// One client's BattlEye session: the login, the command numbers and the pushed lines.
/// All handles of a client share one. A background task does the work.
/// It starts with the first `link` or the first `Events::next`, logs in at once and
/// again after every loss, and ends when the session and every `Events` are dropped.
/// It runs on the Tokio runtime of that first use. If that runtime shuts down while
/// handles live on, commands return `Error::Timeout` after the full timeout and
/// `Events::next` never returns.
pub(crate) struct Session {
    jobs: mpsc::UnboundedSender<Job>,
    /// The task, until the first use starts it.
    task: Mutex<Option<Task>>,
    lines: Lines,
}

impl Session {
    /// Does no I/O and starts nothing. Works outside a runtime.
    pub(crate) fn new(network: Network, host: &str, port: u16, password: &str) -> Session {
        // A password the server cannot take counts as refused from the start.
        let usable = super::password_fits(password);
        let lines = Lines::new(usable);
        let (jobs, queue) = mpsc::unbounded_channel();
        let task = Task {
            network,
            host: host.to_string(),
            port,
            password: password.as_bytes().to_vec(),
            jobs: queue,
            lines: lines.clone(),
            // A time in the past is due, so the first attempt runs as the task starts.
            state: if usable {
                State::Out {
                    login_at: Instant::now(),
                    io_error: None,
                }
            } else {
                State::Refused
            },
        };
        Session {
            jobs,
            task: Mutex::new(Some(task)),
            lines,
        }
    }

    /// A way to run one command. Starts the task on first use.
    pub(crate) fn link(&self) -> Link {
        self.start();
        Link {
            jobs: self.jobs.clone(),
        }
    }

    /// The lines the server pushes from now on. Starts nothing.
    pub(crate) fn events(self: &Arc<Self>) -> Events {
        Events {
            session: Arc::clone(self),
            lines: self.lines.subscribe(),
        }
    }

    /// Starts the task on first use, on the current Tokio runtime.
    /// Panics outside a runtime while the task is not started, and leaves it for a later start.
    fn start(&self) {
        if self.task.lock().unwrap().is_none() {
            return;
        }
        // Found before the task is taken and outside the lock. So a panic here, outside
        // a runtime, neither loses the task nor poisons the lock.
        let runtime = Handle::current();
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            runtime.spawn(task.run());
        }
    }
}

/// A way to run commands on the session, made by `Session::link`.
/// The task serves its calls one at a time, in the order they arrive, and lives on
/// while a link exists.
pub(crate) struct Link {
    jobs: mpsc::UnboundedSender<Job>,
}

impl Link {
    /// Waits until a session is up or the server has refused the password.
    /// `Error::Io` at once while the last login attempt failed because the local system
    /// refused a socket operation. Then it neither waits for nor starts an attempt.
    /// Sends nothing of its own: it waits for the task's next login attempts.
    /// Never returns while the server stays silent or unreachable, so the caller bounds the wait.
    /// Dropping the wait releases the task.
    /// A session that is up now can still be lost before the next `command`.
    pub(crate) async fn ready(&mut self) -> Result<(), Error> {
        let (done, answer) = oneshot::channel();
        // The task holds the receiver as long as this link exists.
        let _ = self.jobs.send(Job::Ready(done));
        // The task drops the job only once this wait is gone, or when the task itself
        // is gone. Then the command finds no task and times out.
        answer.await.unwrap_or(Ok(()))
    }

    /// Runs one command, waiting for the task's next login when no session is up.
    /// `deadline` counts from this call and covers that wait.
    /// `Reply::BadPassword` once the server has refused the password, then without sending.
    /// `Error::Timeout` when the login or the command gets no complete answer in time.
    /// `Error::Io`, without sending, when the login attempt it waits for fails because
    /// the local system refused a socket operation.
    /// The command is sent at most once. It is never sent once this call has been dropped,
    /// and a dropped call does not keep the task waiting. A command already sent runs to
    /// its answer or its deadline.
    pub(crate) async fn command(
        &mut self,
        request: Request,
        deadline: Duration,
    ) -> Result<Reply, Error> {
        let by = deadline_at(deadline);
        let (done, answer) = oneshot::channel();
        // The task holds the receiver as long as this link exists.
        let _ = self.jobs.send(Job::Command(Command {
            text: request.command,
            by,
            done,
        }));
        let answer = async {
            match answer.await {
                Ok(answer) => answer,
                // The task dropped the job because no session can come up in time.
                // The call still ends at its deadline, like every other timeout.
                Err(_) => pending().await,
            }
        };
        timeout_at(by, answer).await.unwrap_or(Err(Error::Timeout))
    }
}

/// The lines the server pushes, made by `Session::events`.
/// The session and its task live on while a stream exists, even after every client is gone.
pub(crate) struct Events {
    /// Keeps the task alive while this stream exists.
    session: Arc<Session>,
    /// `None` once the server has refused the password.
    lines: Option<broadcast::Receiver<String>>,
}

impl Events {
    /// The next pushed line, or `Event::Missed` when this reader fell behind.
    /// Starts the task on first use.
    /// `None` once the server has refused the password. Then no line can arrive.
    pub(crate) async fn next(&mut self) -> Option<Event> {
        self.session.start();
        match self.lines.as_mut()?.recv().await {
            Ok(line) => Some(Event::Line(line)),
            Err(RecvError::Lagged(missed)) => Some(Event::Missed(missed)),
            Err(RecvError::Closed) => None,
        }
    }
}

/// The way out for pushed lines, shared by the session and its task.
/// Closed for good once the server refuses the password.
#[derive(Clone)]
struct Lines(Arc<Mutex<Option<broadcast::Sender<String>>>>);

impl Lines {
    fn new(open: bool) -> Lines {
        let sender = open.then(|| broadcast::channel(EVENT_BUFFER).0);
        Lines(Arc::new(Mutex::new(sender)))
    }

    /// A stream of the lines published from now on. `None` once closed.
    fn subscribe(&self) -> Option<broadcast::Receiver<String>> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .map(broadcast::Sender::subscribe)
    }

    /// Publishes each line of a server message. A `\r` at a line's end and empty lines are dropped.
    fn publish(&self, text: &[u8]) {
        let sender = self.0.lock().unwrap();
        let Some(sender) = sender.as_ref() else {
            return;
        };
        for line in decode_utf8(text).split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if !line.is_empty() {
                // No stream is listening. The line is not wanted.
                let _ = sender.send(line.to_string());
            }
        }
    }

    /// Ends every stream after the lines it still holds, and every stream made later at once.
    fn close(&self) {
        self.0.lock().unwrap().take();
    }
}

/// What a handle asks of the task.
enum Job {
    Command(Command),
    /// Answer once a session is up or the password is refused, or with the local
    /// error of the last login attempt.
    Ready(oneshot::Sender<Result<(), Error>>),
}

/// One command for the task.
struct Command {
    text: Vec<u8>,
    /// The caller's deadline. The command is not sent at or after it.
    by: Instant,
    done: oneshot::Sender<Result<Reply, Error>>,
}

enum State {
    /// No session is up. The next login attempt starts at `login_at`.
    Out {
        login_at: Instant,
        /// Set when the last attempt failed because the local system refused a socket
        /// operation. Jobs then fail at once with `Error::Io`.
        io_error: Option<ErrorKind>,
    },
    /// A session is up. Boxed, because a connection holds 256 message marks.
    In(Box<Connection>),
    /// The server refused the password. Nothing is sent again.
    Refused,
}

impl State {
    /// After a lost session the next attempt starts at once.
    fn lost() -> State {
        State::Out {
            login_at: Instant::now(),
            io_error: None,
        }
    }
}

/// What ended the idle wait.
enum Wake {
    /// A job, or `None` once every handle is gone.
    Job(Option<Job>),
    Datagram(Result<Vec<u8>, Error>),
    /// The state's time: a login attempt or a keep-alive is due.
    Time,
}

struct Task {
    network: Network,
    host: String,
    port: u16,
    password: Vec<u8>,
    jobs: mpsc::UnboundedReceiver<Job>,
    lines: Lines,
    state: State,
}

impl Task {
    /// The idle loop. Returns once every handle is gone.
    async fn run(mut self) {
        loop {
            let (socket, until) = match &self.state {
                State::Out { login_at, .. } => (None, Some(*login_at)),
                State::In(connection) => (Some(&connection.socket), Some(connection.keepalive_at)),
                State::Refused => (None, None),
            };
            match wait(&mut self.jobs, socket, until).await {
                Wake::Job(None) => return,
                Wake::Job(Some(job)) => self.serve(job).await,
                Wake::Datagram(datagram) => {
                    if let State::In(connection) = &mut self.state {
                        let read = match datagram {
                            Ok(datagram) => connection.sort(&datagram).await.map(drop),
                            Err(err) => Err(err),
                        };
                        if read.is_err() {
                            self.state = State::lost();
                        }
                    }
                }
                Wake::Time => match &mut self.state {
                    State::Out { .. } => self.log_in().await,
                    State::In(connection) => {
                        if connection.keep_alive().await.is_err() {
                            self.state = State::lost();
                        }
                    }
                    State::Refused => {}
                },
            }
        }
    }

    /// Runs one job. Without a session it waits for the next attempts, as far as the
    /// job allows, and never moves an attempt.
    async fn serve(&mut self, job: Job) {
        match job {
            Job::Command(mut command) => {
                let Some(settled) = self.settle(&mut command.done).await else {
                    return;
                };
                let answer = match (settled, &mut self.state) {
                    (Err(err), _) => Err(err),
                    (Ok(()), State::In(connection)) => {
                        // The caller is told `Error::Timeout` at its deadline. A command
                        // sent from then on would run behind its back.
                        if Instant::now() >= command.by {
                            return;
                        }
                        let answer = connection.command(&command.text, command.by).await;
                        // Without a complete answer the client cannot know whether the
                        // server took the number, so it cannot use the next one.
                        if answer.is_err() {
                            self.state = State::lost();
                        }
                        answer
                    }
                    // Settled without a session or an error means refused.
                    (Ok(()), _) => Ok(Reply::BadPassword),
                };
                let _ = command.done.send(answer);
            }
            Job::Ready(mut done) => {
                if let Some(settled) = self.settle(&mut done).await {
                    let _ = done.send(settled);
                }
            }
        }
    }

    /// Runs the due login attempts until a session is up or the password is refused,
    /// and returns `Ok` then. Returns `Error::Io` at once while the last attempt failed
    /// locally. Returns `None`, and the job is to be dropped, once the caller behind
    /// `done` is gone.
    async fn settle<T>(&mut self, done: &mut oneshot::Sender<T>) -> Option<Result<(), Error>> {
        loop {
            // A caller that went away is not waiting. Sending its command would run it
            // behind its back. Checked again after every login attempt.
            if done.is_closed() {
                return None;
            }
            let State::Out { login_at, io_error } = self.state else {
                return Some(Ok(()));
            };
            // The caller hears of a local failure at once, as with the other families.
            // The next attempt still runs at its time and clears the error if it gets
            // past the local system.
            if let Some(kind) = io_error {
                return Some(Err(Error::Io(kind)));
            }
            // A caller that goes away during the wait ends it, so no login packet goes
            // out for a job nobody waits for. A command's caller goes away at its
            // deadline, which frees the idle loop to notice that the last handle is gone.
            if timeout_at(login_at, done.closed()).await.is_ok() {
                return None;
            }
            self.log_in().await;
        }
    }

    /// One login attempt on a new socket, `LOGIN_WAIT` in all, name lookup included.
    /// A refusal closes the event streams. Any other failure makes the next attempt
    /// due `LOGIN_RETRY` after the start of this one, and an `Error::Io` is kept for
    /// the jobs until then.
    async fn log_in(&mut self) {
        let start = Instant::now();
        let at = start + LOGIN_WAIT;
        let attempt = async {
            let socket = self.network.open(&self.host, self.port).await?;
            let mut connection = Connection::new(socket, self.lines.clone());
            connection
                .socket
                .send(&packet::login(&self.password))
                .await?;
            while let Some(packet) = connection.read(at).await? {
                if let Packet::Login(accepted) = packet {
                    return Ok(accepted.then_some(connection));
                }
            }
            Err(Error::Timeout)
        };
        self.state = match timeout_at(at, attempt).await {
            Ok(Ok(Some(connection))) => State::In(Box::new(connection)),
            Ok(Ok(None)) => {
                self.lines.close();
                State::Refused
            }
            failed => {
                // A silent or unreachable server is a timeout, and the next attempt
                // may reach it. Only the local system refusing a socket is reported.
                let io_error = match failed {
                    Ok(Err(Error::Io(kind))) => Some(kind),
                    _ => None,
                };
                State::Out {
                    login_at: start + LOGIN_RETRY,
                    io_error,
                }
            }
        };
    }
}

/// The first of: a job, a datagram on `socket`, or the time `until`.
/// Without a socket or a time, only a job ends the wait.
async fn wait(
    jobs: &mut mpsc::UnboundedReceiver<Job>,
    socket: Option<&Socket>,
    until: Option<Instant>,
) -> Wake {
    let mut datagram = pin!(async {
        match socket {
            Some(socket) => socket.recv().await,
            None => pending().await,
        }
    });
    let first = poll_fn(|cx| {
        if let Poll::Ready(job) = jobs.poll_recv(cx) {
            return Poll::Ready(Wake::Job(job));
        }
        datagram.as_mut().poll(cx).map(Wake::Datagram)
    });
    match until {
        Some(at) => timeout_at(at, first).await.unwrap_or(Wake::Time),
        None => first.await,
    }
}

/// One socket to the server, from its login attempt on, and what was counted on it.
/// Every error from a method means the session is lost.
struct Connection {
    socket: Socket,
    /// The number of the next command packet.
    next_seq: u8,
    /// `KEEPALIVE` after the last command packet.
    keepalive_at: Instant,
    /// One mark per message number delivered on this socket.
    delivered: [bool; 256],
    lines: Lines,
}

impl Connection {
    fn new(socket: Socket, lines: Lines) -> Connection {
        Connection {
            socket,
            next_seq: 0,
            keepalive_at: Instant::now() + KEEPALIVE,
            delivered: [false; 256],
            lines,
        }
    }

    /// Sends `text` as the next command and collects its answer until `by`.
    /// `Error::Timeout` without a complete answer by then.
    /// `Error::Protocol` for part data that cannot be joined.
    async fn command(&mut self, text: &[u8], by: Instant) -> Result<Reply, Error> {
        let seq = self.take_seq();
        self.send_command(seq, text).await?;
        let mut parts = Parts::default();
        while let Some(packet) = self.read(by).await? {
            // An answer with another number is late or noise.
            if let Packet::Reply { seq: s, part, text } = packet {
                if s == seq {
                    if let Some(whole) = parts.push(part, text)? {
                        return Ok(Reply::Text(decode_utf8(&whole)));
                    }
                }
            }
        }
        Err(Error::Timeout)
    }

    /// Sends an empty command with the next number, up to `KEEPALIVE_SENDS` times,
    /// `KEEPALIVE_WAIT` apart, until an answer with that number arrives.
    /// `Error::Timeout` when none does.
    async fn keep_alive(&mut self) -> Result<(), Error> {
        let seq = self.take_seq();
        for _ in 0..KEEPALIVE_SENDS {
            self.send_command(seq, b"").await?;
            let at = Instant::now() + KEEPALIVE_WAIT;
            while let Some(packet) = self.read(at).await? {
                if matches!(packet, Packet::Reply { seq: s, .. } if s == seq) {
                    return Ok(());
                }
            }
        }
        Err(Error::Timeout)
    }

    fn take_seq(&mut self) -> u8 {
        let seq = self.next_seq;
        self.next_seq = seq.wrapping_add(1);
        seq
    }

    /// Sends command packet `seq`. A keep-alive is due `KEEPALIVE` after it.
    async fn send_command(&mut self, seq: u8, text: &[u8]) -> Result<(), Error> {
        self.socket.send(&packet::command(seq, text)).await?;
        self.keepalive_at = Instant::now() + KEEPALIVE;
        Ok(())
    }

    /// The next packet that is not a server message, or `None` at `at`.
    async fn read(&mut self, at: Instant) -> Result<Option<Packet>, Error> {
        while let Some(datagram) = recv_by(&self.socket, at).await? {
            if let Some(packet) = self.sort(&datagram).await? {
                return Ok(Some(packet));
            }
        }
        Ok(None)
    }

    /// Takes one datagram. Acknowledges and publishes a server message.
    /// Drops what does not decode. Returns any other packet.
    async fn sort(&mut self, datagram: &[u8]) -> Result<Option<Packet>, Error> {
        match packet::decode(datagram) {
            Ok(Packet::Message { seq, text }) => {
                // The server sends a message until it is acknowledged, so a repeat
                // gets an acknowledgement too.
                self.socket.send(&packet::ack(seq)).await?;
                let seq = usize::from(seq);
                if !self.delivered[seq] {
                    // Clearing the mark half the counter ahead keeps no mark until the
                    // counter comes round, while a late message is still a repeat.
                    self.delivered[seq] = true;
                    self.delivered[(seq + 128) % 256] = false;
                    self.lines.publish(&text);
                }
                Ok(None)
            }
            Ok(packet) => Ok(Some(packet)),
            // UDP delivers noise and damaged datagrams.
            Err(_) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battleye::fixtures::*;
    use crate::battleye::packet;
    use crate::net::fake::{self, FakeServer, fake};
    use tokio::task::JoinHandle;
    use tokio::time::{sleep, sleep_until, timeout};

    const HOUR: Duration = Duration::from_secs(3600);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A session with `password` on a new fake network, for 10.0.0.5:2306.
    fn session(password: &str) -> (Arc<Session>, FakeServer) {
        let (network, server) = fake();
        let session = Session::new(network, "10.0.0.5", 2306, password);
        (Arc::new(session), server)
    }

    /// A session with the password `test`, logged in now, without a command.
    async fn up() -> (Arc<Session>, FakeServer, fake::Request) {
        let (session, mut server) = session("test");
        drop(session.link());
        let socket = accept_login(&mut server).await;
        (session, server, socket)
    }

    /// Runs `command` on a link of its own, in a task.
    fn run(
        session: &Session,
        command: &str,
        deadline: Duration,
    ) -> JoinHandle<Result<Reply, Error>> {
        let mut link = session.link();
        let request = Request::command_only(command);
        tokio::spawn(async move { link.command(request, deadline).await })
    }

    /// Runs `players`, checks that its packet carries `seq`, and answers `OK` on `socket`.
    /// The answer reaches the command only if it was sent from `socket`.
    async fn players(session: &Session, server: &mut FakeServer, socket: &fake::Request, seq: u8) {
        let call = run(session, "players", secs(5));
        assert_eq!(
            server.request().await.bytes,
            packet::command(seq, b"players")
        );
        assert!(socket.reply(&reply(seq, b"OK")));
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    fn text(s: &str) -> Result<Reply, Error> {
        Ok(Reply::Text(s.into()))
    }

    fn line(s: &str) -> Option<Event> {
        Some(Event::Line(s.into()))
    }

    /// The next event. Fails the test after an hour without one.
    async fn next(events: &mut Events) -> Option<Event> {
        timeout(HOUR, events.next())
            .await
            .expect("an event within an hour")
    }

    /// Whether no event comes within a second.
    async fn quiet(events: &mut Events) -> bool {
        timeout(secs(1), events.next()).await.is_err()
    }

    // Login and commands.

    #[tokio::test(start_paused = true)]
    async fn ready_waits_for_the_scheduled_attempt() {
        let (session, mut server) = session("test");
        let mut link = session.link();
        let first = server.request().await;
        assert_eq!(first.bytes, LOGIN_TEST);
        // The first attempt fails at 2 s. The next one is due at 5 s.
        sleep(secs(3)).await;
        let ready = async {
            assert_eq!(link.ready().await, Ok(()));
            Instant::now()
        };
        let (ready_at, again) = tokio::join!(ready, accept_login(&mut server));
        assert_eq!(again.at - first.at, secs(5), "no attempt of its own");
        assert_eq!(ready_at, again.at);
    }

    #[tokio::test(start_paused = true)]
    async fn ready_returns_once_the_password_is_refused() {
        let start = Instant::now();
        let (session, mut server) = session("test");
        let mut link = session.link();
        let ready = async {
            assert_eq!(link.ready().await, Ok(()));
            Instant::now()
        };
        let (ready_at, _) = tokio::join!(ready, async {
            let login = server.request().await;
            sleep(secs(1)).await;
            assert!(login.reply(&LOGIN_REFUSED));
        });
        assert_eq!(ready_at - start, secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_wait_leaves_nothing_behind() {
        let (session, mut server) = session("test");
        let mut link = session.link();
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
        assert!(timeout(secs(1), link.ready()).await.is_err());
        drop(link);
        drop(session);
        // A task still serving the wait would log in again at 5 s.
        sleep(HOUR).await;
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_local_error_fails_ready_at_once() {
        let (session, mut server) = session("test");
        server.fail_next_open();
        let start = Instant::now();
        let mut link = session.link();
        let denied = Ok(Err(Error::Io(std::io::ErrorKind::PermissionDenied)));
        assert_eq!(timeout(HOUR, link.ready()).await, denied);
        assert_eq!(start.elapsed(), Duration::ZERO);
        // A later wait neither waits for the attempt at 5 s nor starts one.
        sleep_until(start + secs(1)).await;
        assert_eq!(timeout(HOUR, link.ready()).await, denied);
        assert_eq!(start.elapsed(), secs(1));
        assert!(server.try_request().is_none(), "no login packet");
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_attempt_clears_a_local_error() {
        let (session, mut server) = session("test");
        server.fail_next_open();
        let start = Instant::now();
        let mut link = session.link();
        let first = timeout(HOUR, link.ready()).await;
        assert!(matches!(first, Ok(Err(Error::Io(_)))), "{first:?}");
        let socket = accept_login(&mut server).await;
        assert_eq!(socket.at - start, secs(5));
        assert_eq!(link.ready().await, Ok(()));
        assert_eq!(start.elapsed(), secs(5));
        players(&session, &mut server, &socket, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_command_logs_in_and_runs() {
        let (session, mut server) = session("test");
        let call = run(&session, "players", secs(5));
        let socket = accept_login(&mut server).await;
        assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
        assert!(socket.reply(&REPLY_OK_0));
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn later_commands_count_up_on_the_same_session() {
        let (session, mut server, socket) = up().await;
        for seq in 0..3 {
            players(&session, &mut server, &socket, seq).await;
        }
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "one login packet in all");
    }

    #[tokio::test(start_paused = true)]
    async fn the_number_wraps_after_255() {
        let (session, mut server, socket) = up().await;
        for seq in (0..=255).chain([0]) {
            players(&session, &mut server, &socket, seq).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_empty_answer_is_empty_text() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&reply(0, b""));
        assert_eq!(call.await.unwrap(), text(""));
    }

    #[tokio::test(start_paused = true)]
    async fn text_is_decoded_as_utf8_after_joining() {
        let (session, mut server, socket) = up().await;
        // The cut falls between the two bytes of the `ü`.
        let (head, tail) = "gr\u{fc}\u{df}e".as_bytes().split_at(3);
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&part(0, 2, 0, head));
        socket.reply(&part(0, 2, 1, tail));
        assert_eq!(call.await.unwrap(), text("gr\u{fc}\u{df}e"));

        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&reply(1, b"\xff"));
        assert_eq!(call.await.unwrap(), text("\u{fffd}"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_split_answer_is_joined() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&PART_0_OF_2);
        socket.reply(&PART_1_OF_2);
        assert_eq!(call.await.unwrap(), text("abcdef"));

        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&part(1, 2, 1, b"def"));
        socket.reply(&part(1, 2, 0, b"abc"));
        assert_eq!(call.await.unwrap(), text("abcdef"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_part_is_ignored() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&part(0, 3, 0, b"a"));
        socket.reply(&part(0, 3, 0, b"X"));
        socket.reply(&part(0, 3, 1, b"b"));
        socket.reply(&part(0, 3, 2, b"c"));
        assert_eq!(call.await.unwrap(), text("abc"));
    }

    #[tokio::test(start_paused = true)]
    async fn slow_parts_are_awaited() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        for index in 0..10 {
            sleep(ms(33)).await;
            socket.reply(&part(0, 10, index, format!("p{index}").as_bytes()));
        }
        assert_eq!(call.await.unwrap(), text("p0p1p2p3p4p5p6p7p8p9"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_missing_part_at_the_deadline_is_a_timeout() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&part(0, 2, 0, b"a"));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_with_another_number_is_dropped() {
        let (session, mut server, socket) = up().await;
        players(&session, &mut server, &socket, 0).await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&reply(0, b"late"));
        socket.reply(&reply(1, b"right"));
        assert_eq!(call.await.unwrap(), text("right"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_broken_datagram_is_dropped() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        let mut bad_crc = REPLY_OK_0;
        bad_crc[3] ^= 1;
        socket.reply(b"garbage");
        socket.reply(&bad_crc);
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_login_answer_is_dropped() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&LOGIN_ACCEPTED);
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn impossible_part_data_fails_the_command() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        server.request().await;
        socket.reply(&part(0, 0, 0, b"x"));
        assert_eq!(call.await.unwrap(), Err(Error::Protocol));
        let again = accept_login(&mut server).await;
        assert!(!socket.reply(b"x"), "the old socket is closed");
        players(&session, &mut server, &again, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_login_gives_bad_password() {
        let (session, mut server) = session("test");
        let call = run(&session, "players", secs(5));
        let login = server.request().await;
        assert_eq!(login.bytes, LOGIN_TEST);
        login.reply(&LOGIN_REFUSED);
        assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "no command packet");
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_refusal_nothing_is_sent_again() {
        let (session, mut server) = session("test");
        let call = run(&session, "players", secs(5));
        server.request().await.reply(&LOGIN_REFUSED);
        assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
        assert_eq!(start.elapsed(), Duration::ZERO);
        sleep(HOUR).await;
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_login_is_a_timeout_and_the_command_stays_unsent() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "players", secs(4));
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(4));
        assert!(server.try_request().is_none(), "no command packet");
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_deadline_bounds_the_login() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "players", ms(500));
        server.request().await;
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), ms(500));
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_does_not_start_an_extra_login() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let a = run(&session, "players", secs(1));
        let first = server.request().await;
        assert_eq!(
            (first.bytes.as_slice(), first.at - start),
            (&LOGIN_TEST[..], Duration::ZERO)
        );
        assert_eq!(a.await.unwrap(), Err(Error::Timeout));

        sleep_until(start + secs(3)).await;
        let b = run(&session, "players", secs(5));
        let second = server.request().await;
        assert_eq!(
            (second.bytes.as_slice(), second.at - start),
            (&LOGIN_TEST[..], secs(5))
        );
        assert!(second.reply(&LOGIN_ACCEPTED));
        let command = server.request().await;
        assert_eq!(
            (command.bytes.as_slice(), command.at - start),
            (&COMMAND_PLAYERS_0[..], secs(5))
        );
        second.reply(&REPLY_OK_0);
        assert_eq!(b.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_whose_deadline_passed_during_a_login_is_not_sent() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "kick 3", ms(500));
        let socket = server.request().await;
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), ms(500));
        sleep_until(start + secs(1)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "kick 3 is never sent");
        players(&session, &mut server, &socket, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_at_its_deadline_is_not_sent() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "kick 3", ms(500));
        let socket = server.request().await;
        sleep_until(start + ms(500)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "kick 3 is never sent");
        players(&session, &mut server, &socket, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_name_lookup_is_bounded() {
        let (session, mut server) = session("test");
        server.set_open_delay(secs(30));
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(5));
        assert!(server.try_request().is_none(), "no socket was opened");
        server.set_open_delay(Duration::ZERO);
        let socket = accept_login(&mut server).await;
        players(&session, &mut server, &socket, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_login_answer_still_counts() {
        // Accepted at 1.9 s: the command goes out, and an answer 3 s later is in time.
        {
            let (session, mut server) = session("test");
            let start = Instant::now();
            let call = run(&session, "players", secs(5));
            let socket = server.request().await;
            sleep_until(start + ms(1900)).await;
            assert!(socket.reply(&LOGIN_ACCEPTED));
            let command = server.request().await;
            assert_eq!(command.at - start, ms(1900));
            sleep(secs(3)).await;
            socket.reply(&REPLY_OK_0);
            assert_eq!(call.await.unwrap(), text("OK"));
        }
        // An answer 3.2 s after the command is past the deadline of the call.
        {
            let (session, mut server) = session("test");
            let start = Instant::now();
            let call = run(&session, "players", secs(5));
            let socket = server.request().await;
            sleep_until(start + ms(1900)).await;
            assert!(socket.reply(&LOGIN_ACCEPTED));
            server.request().await;
            assert_eq!(call.await.unwrap(), Err(Error::Timeout));
            assert_eq!(start.elapsed(), secs(5));
            sleep_until(start + ms(5100)).await;
            assert!(!socket.reply(&REPLY_OK_0), "the session ended");
        }
        // Accepted at 2.1 s: the attempt is over and its socket closed.
        {
            let (session, mut server) = session("test");
            let start = Instant::now();
            let _call = run(&session, "players", secs(5));
            let socket = server.request().await;
            sleep_until(start + ms(2100)).await;
            assert!(!socket.reply(&LOGIN_ACCEPTED));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn login_attempts_repeat_five_seconds_apart() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let _call = run(&session, "players", secs(5));
        let mut logins = Vec::new();
        for n in 0..3 {
            let login = server.request().await;
            assert_eq!(
                (login.bytes.as_slice(), login.at - start),
                (&LOGIN_TEST[..], secs(5 * n))
            );
            logins.push(login);
        }
        for old in &logins[..2] {
            assert!(!old.reply(b"x"), "an earlier socket is closed");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_during_a_login_attempt_uses_that_session() {
        let (session, mut server) = session("test");
        let mut events = session.events();
        let reader = tokio::spawn(async move { events.next().await });
        let start = Instant::now();
        let socket = server.request().await;
        assert_eq!(socket.bytes, LOGIN_TEST);
        sleep_until(start + secs(1)).await;
        let call = run(&session, "players", secs(5));
        sleep_until(start + ms(1500)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        let command = server.request().await;
        assert_eq!(command.bytes, COMMAND_PLAYERS_0, "one login packet in all");
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
        reader.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn an_unusable_password_sends_nothing_and_ends_streams() {
        for password in ["", &"p".repeat(33), "a\nb"] {
            let (session, mut server) = session(password);
            let mut events = session.events();
            let start = Instant::now();
            assert_eq!(next(&mut events).await, None, "{password:?}");
            assert_eq!(start.elapsed(), Duration::ZERO);
            sleep(HOUR).await;
            assert!(server.try_request().is_none(), "{password:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn messages_before_the_login_answer_are_acknowledged() {
        let (session, mut server) = session("test");
        let mut events = session.events();
        let call = run(&session, "players", secs(5));
        let socket = server.request().await;
        socket.reply(&message(0, "x"));
        assert_eq!(server.request().await.bytes, ACK_0);
        assert_eq!(next(&mut events).await, line("x"));
        socket.reply(&LOGIN_ACCEPTED);
        assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    // Lost answers and lost sessions.

    #[tokio::test(start_paused = true)]
    async fn a_command_without_an_answer_ends_the_session() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        let call = run(&session, "kick 3", secs(5));
        assert_eq!(server.request().await.bytes, packet::command(0, b"kick 3"));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(5));
        // The next datagram is the login, so the command went out once.
        let again = server.request().await;
        assert_eq!(
            (again.bytes.as_slice(), again.at - start),
            (&LOGIN_TEST[..], secs(5))
        );
        assert!(!socket.reply(b"x"), "the old socket is closed");
        assert!(again.reply(&LOGIN_ACCEPTED));
        players(&session, &mut server, &again, 0).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_restarted_server_costs_one_command() {
        let (session, mut server, socket) = up().await;
        players(&session, &mut server, &socket, 0).await;
        players(&session, &mut server, &socket, 1).await;
        let third = run(&session, "players", secs(5));
        assert_eq!(server.request().await.bytes, packet::command(2, b"players"));
        assert_eq!(third.await.unwrap(), Err(Error::Timeout));
        let again = accept_login(&mut server).await;
        players(&session, &mut server, &again, 0).await;
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "the fourth is sent once");
    }

    #[tokio::test(start_paused = true)]
    async fn the_task_logs_in_again_without_a_command() {
        let (_session, mut server, _socket) = up().await;
        let start = Instant::now();
        for at in [30, 32, 34] {
            let sent = server.request().await;
            assert_eq!(
                (sent.bytes.as_slice(), sent.at - start),
                (&KEEPALIVE_0[..], secs(at))
            );
        }
        for at in [36, 41, 46] {
            let sent = server.request().await;
            assert_eq!(
                (sent.bytes.as_slice(), sent.at - start),
                (&LOGIN_TEST[..], secs(at))
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_of_the_tasks_own_login_latches() {
        let (session, mut server, _socket) = up().await;
        for _ in 0..3 {
            assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        }
        let again = server.request().await;
        assert_eq!(again.bytes, LOGIN_TEST);
        again.reply(&LOGIN_REFUSED);
        sleep(HOUR).await;
        assert!(server.try_request().is_none());
        let start = Instant::now();
        let call = run(&session, "players", secs(5));
        assert_eq!(call.await.unwrap(), Ok(Reply::BadPassword));
        assert_eq!(start.elapsed(), Duration::ZERO);
        sleep(secs(1)).await;
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_on_a_session_that_is_up_is_dropped() {
        let (session, mut server, socket) = up().await;
        let mut events = session.events();
        players(&session, &mut server, &socket, 0).await;
        assert!(socket.reply(&LOGIN_REFUSED));
        assert!(quiet(&mut events).await, "the stream has not ended");
        players(&session, &mut server, &socket, 1).await;
        assert!(quiet(&mut events).await, "the stream has not ended");
    }

    // Keep-alive.

    #[tokio::test(start_paused = true)]
    async fn a_keep_alive_goes_out_after_thirty_idle_seconds() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        players(&session, &mut server, &socket, 0).await;
        let keep_alive = server.request().await;
        assert_eq!(
            (keep_alive.bytes.as_slice(), keep_alive.at - start),
            (&KEEPALIVE_1[..], secs(30))
        );
        socket.reply(&reply(1, b""));
        let keep_alive = server.request().await;
        assert_eq!(
            (keep_alive.bytes, keep_alive.at - start),
            (packet::command(2, b""), secs(60))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_moves_the_keep_alive() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        sleep(secs(20)).await;
        players(&session, &mut server, &socket, 0).await;
        let keep_alive = server.request().await;
        assert_eq!(
            (keep_alive.bytes.as_slice(), keep_alive.at - start),
            (&KEEPALIVE_1[..], secs(50))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_after_a_keep_alive_takes_the_next_number() {
        let (session, mut server, socket) = up().await;
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        socket.reply(&reply(0, b""));
        players(&session, &mut server, &socket, 1).await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_unanswered_keep_alive_is_sent_three_times() {
        let (_session, mut server, socket) = up().await;
        let start = Instant::now();
        for at in [30, 32, 34] {
            let sent = server.request().await;
            assert_eq!(
                (sent.bytes.as_slice(), sent.at - start),
                (&KEEPALIVE_0[..], secs(at))
            );
        }
        let again = server.request().await;
        assert_eq!(
            (again.bytes.as_slice(), again.at - start),
            (&LOGIN_TEST[..], secs(36))
        );
        assert!(!socket.reply(b"x"), "the old socket is closed");
    }

    #[tokio::test(start_paused = true)]
    async fn a_keep_alive_answered_on_the_second_send_keeps_the_session() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        server.request().await;
        assert_eq!(server.request().await.at - start, secs(32));
        sleep_until(start + ms(32_500)).await;
        socket.reply(&reply(0, b""));
        sleep_until(start + secs(40)).await;
        assert!(server.try_request().is_none(), "no login");
        players(&session, &mut server, &socket, 1).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_keep_alive_answered_by_another_number_is_not_answered() {
        let (_session, mut server, socket) = up().await;
        let start = Instant::now();
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        socket.reply(&reply(5, b""));
        for at in [32, 34] {
            let sent = server.request().await;
            assert_eq!(
                (sent.bytes.as_slice(), sent.at - start),
                (&KEEPALIVE_0[..], secs(at))
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_does_not_move_the_keep_alive() {
        let (_session, mut server, socket) = up().await;
        let start = Instant::now();
        sleep(secs(20)).await;
        socket.reply(&message(0, "x"));
        assert_eq!(server.request().await.bytes, ACK_0);
        let keep_alive = server.request().await;
        assert_eq!(
            (keep_alive.bytes.as_slice(), keep_alive.at - start),
            (&KEEPALIVE_0[..], secs(30))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_waits_for_a_running_keep_alive() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        sleep_until(start + secs(31)).await;
        let call = run(&session, "players", secs(5));
        let again = server.request().await;
        assert_eq!(
            (again.bytes.as_slice(), again.at - start),
            (&KEEPALIVE_0[..], secs(32))
        );
        sleep_until(start + ms(32_500)).await;
        assert!(
            server.try_request().is_none(),
            "no command while the keep-alive runs"
        );
        socket.reply(&reply(0, b""));
        let command = server.request().await;
        assert_eq!(
            (command.bytes, command.at - start),
            (packet::command(1, b"players"), ms(32_500))
        );
        socket.reply(&reply(1, b"OK"));
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_whose_deadline_passed_behind_a_keep_alive_is_not_sent() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        sleep_until(start + secs(31)).await;
        let call = run(&session, "kick 3", secs(1));
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(32));
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        sleep_until(start + ms(32_500)).await;
        socket.reply(&reply(0, b""));
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "no kick 3 and no login");
        players(&session, &mut server, &socket, 1).await;
    }

    // Messages and events.

    #[tokio::test(start_paused = true)]
    async fn a_message_is_acknowledged_and_delivered() {
        let (session, mut server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "Player #3 Ann connected"));
        assert_eq!(server.request().await.bytes, ACK_0);
        assert_eq!(next(&mut events).await, line("Player #3 Ann connected"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_during_a_command_is_acknowledged_at_once() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        let command = server.request().await;
        sleep(ms(100)).await;
        socket.reply(&message(0, "x"));
        let ack = server.request().await;
        assert_eq!(
            (ack.bytes.as_slice(), ack.at - command.at),
            (&ACK_0[..], ms(100))
        );
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_repeated_message_is_acknowledged_and_delivered_once() {
        let (session, mut server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "x"));
        socket.reply(&message(0, "x"));
        assert_eq!(server.request().await.bytes, ACK_0);
        assert_eq!(server.request().await.bytes, ACK_0);
        assert_eq!(next(&mut events).await, line("x"));
        assert!(quiet(&mut events).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_message_with_the_same_text_is_delivered() {
        let (session, _server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "x"));
        socket.reply(&message(1, "x"));
        assert_eq!(next(&mut events).await, line("x"));
        assert_eq!(next(&mut events).await, line("x"));
    }

    #[tokio::test(start_paused = true)]
    async fn an_older_message_after_a_newer_one_is_a_repeat() {
        let (session, mut server, socket) = up().await;
        let mut events = session.events();
        for seq in [0, 1, 0] {
            socket.reply(&message(seq, &format!("m{seq}")));
        }
        for ack in [ACK_0, ACK_1, ACK_0] {
            assert_eq!(server.request().await.bytes, ack);
        }
        assert_eq!(next(&mut events).await, line("m0"));
        assert_eq!(next(&mut events).await, line("m1"));
        assert!(quiet(&mut events).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_message_is_still_delivered() {
        let (session, _server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(1, "b"));
        socket.reply(&message(0, "a"));
        assert_eq!(next(&mut events).await, line("b"));
        assert_eq!(next(&mut events).await, line("a"));
        socket.reply(&message(0, "a"));
        socket.reply(&message(1, "b"));
        assert!(quiet(&mut events).await);
    }

    #[tokio::test(start_paused = true)]
    async fn the_message_number_wraps() {
        let (session, _server, socket) = up().await;
        let mut events = session.events();
        for seq in 0..=255 {
            socket.reply(&message(seq, &format!("m{seq}")));
        }
        for seq in 0..3 {
            socket.reply(&message(seq, &format!("new{seq}")));
        }
        for seq in 0..=255 {
            assert_eq!(next(&mut events).await, line(&format!("m{seq}")));
        }
        for seq in 0..3 {
            assert_eq!(next(&mut events).await, line(&format!("new{seq}")));
        }
        socket.reply(&message(2, "new2"));
        assert!(quiet(&mut events).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_login_expects_message_zero_again() {
        let (session, mut server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "a"));
        assert_eq!(next(&mut events).await, line("a"));
        assert_eq!(server.request().await.bytes, ACK_0);
        let call = run(&session, "players", secs(5));
        server.request().await;
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        let again = accept_login(&mut server).await;
        again.reply(&message(0, "b"));
        assert_eq!(next(&mut events).await, line("b"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_is_split_into_lines() {
        let (session, _server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "Script Log: #1\na\r\n\nb"));
        assert_eq!(next(&mut events).await, line("Script Log: #1"));
        assert_eq!(next(&mut events).await, line("a"));
        assert_eq!(next(&mut events).await, line("b"));
        assert!(quiet(&mut events).await);
    }

    #[tokio::test(start_paused = true)]
    async fn the_own_login_line_is_delivered() {
        let (session, _server, socket) = up().await;
        let mut events = session.events();
        socket.reply(&message(0, "RCon admin #0 (10.0.0.1:52341) logged in"));
        assert_eq!(
            next(&mut events).await,
            line("RCon admin #0 (10.0.0.1:52341) logged in")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_next_starts_the_task() {
        let (session, mut server) = session("test");
        let mut events = session.events();
        sleep(HOUR).await;
        assert!(server.try_request().is_none(), "events() starts nothing");
        let start = Instant::now();
        let reader = tokio::spawn(async move { events.next().await });
        let login = server.request().await;
        assert_eq!((login.bytes.as_slice(), login.at), (&LOGIN_TEST[..], start));
        reader.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn events_made_before_the_start_see_the_first_line() {
        let (session, mut server) = session("test");
        let mut events = session.events();
        drop(session.link());
        let socket = accept_login(&mut server).await;
        socket.reply(&message(0, "first"));
        assert_eq!(next(&mut events).await, line("first"));
    }

    #[tokio::test(start_paused = true)]
    async fn two_streams_get_every_line() {
        let (session, _server, socket) = up().await;
        let mut a = session.events();
        let mut b = session.events();
        socket.reply(&message(0, "one"));
        socket.reply(&message(1, "two"));
        for events in [&mut a, &mut b] {
            assert_eq!(next(events).await, line("one"));
            assert_eq!(next(events).await, line("two"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_reader_is_told_what_it_missed() {
        let (session, _server, socket) = up().await;
        let mut slow = session.events();
        let mut fast = session.events();
        for n in 1..=1030u32 {
            socket.reply(&message(((n - 1) % 256) as u8, &format!("line {n}")));
            assert_eq!(next(&mut fast).await, line(&format!("line {n}")));
        }
        assert_eq!(next(&mut slow).await, Some(Event::Missed(6)));
        assert_eq!(next(&mut slow).await, line("line 7"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_ends_every_stream() {
        let (session, mut server) = session("test");
        let mut waiting = session.events();
        let reader = tokio::spawn(async move {
            let first = next(&mut waiting).await;
            (first, waiting)
        });
        server.request().await.reply(&LOGIN_REFUSED);
        let (first, mut waiting) = reader.await.unwrap();
        assert_eq!(first, None);
        assert_eq!(next(&mut waiting).await, None);
        let start = Instant::now();
        let mut later = session.events();
        assert_eq!(next(&mut later).await, None);
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn lines_before_a_refusal_are_still_read() {
        let (session, mut server) = session("test");
        let mut events = session.events();
        drop(session.link());
        let socket = server.request().await;
        socket.reply(&message(0, "a"));
        socket.reply(&message(1, "b"));
        socket.reply(&LOGIN_REFUSED);
        sleep(secs(1)).await;
        assert_eq!(next(&mut events).await, line("a"));
        assert_eq!(next(&mut events).await, line("b"));
        assert_eq!(next(&mut events).await, None);
    }

    // The end of the task.

    #[tokio::test(start_paused = true)]
    async fn the_task_ends_with_the_last_handle() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        let events = session.events();
        drop(session);
        let keep_alive = server.request().await;
        assert_eq!(
            (keep_alive.bytes.as_slice(), keep_alive.at - start),
            (&KEEPALIVE_0[..], secs(30))
        );
        socket.reply(&reply(0, b""));
        sleep(ms(1)).await;
        drop(events);
        sleep(ms(1)).await;
        assert!(!socket.reply(b"x"), "the socket is closed");
        sleep(HOUR).await;
        assert!(server.try_request().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_keeps_the_task_for_its_command() {
        let (session, mut server, socket) = up().await;
        let call = run(&session, "players", secs(5));
        drop(session);
        assert_eq!(server.request().await.bytes, COMMAND_PLAYERS_0);
        socket.reply(&REPLY_OK_0);
        assert_eq!(call.await.unwrap(), text("OK"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_command_does_not_hold_the_task() {
        let (session, mut server) = session("test");
        let call = run(&session, "players", Duration::MAX);
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
        call.abort();
        drop(session);
        sleep(HOUR).await;
        assert!(
            server.try_request().is_none(),
            "no login after the last handle"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_cancelled_behind_a_keep_alive_is_not_sent() {
        let (session, mut server, socket) = up().await;
        let start = Instant::now();
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        sleep_until(start + secs(31)).await;
        let call = run(&session, "kick 3", secs(5));
        sleep_until(start + ms(31_500)).await;
        call.abort();
        assert_eq!(server.request().await.bytes, KEEPALIVE_0);
        sleep_until(start + ms(32_500)).await;
        socket.reply(&reply(0, b""));
        sleep(secs(1)).await;
        assert!(server.try_request().is_none(), "kick 3 is never sent");
        players(&session, &mut server, &socket, 1).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_cancelled_during_a_login_is_not_sent() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        let call = run(&session, "kick 3", Duration::MAX);
        let socket = server.request().await;
        assert_eq!(socket.bytes, LOGIN_TEST);
        sleep_until(start + secs(1)).await;
        call.abort();
        drop(session);
        sleep_until(start + ms(1500)).await;
        assert!(socket.reply(&LOGIN_ACCEPTED));
        sleep(ms(1)).await;
        assert!(!socket.reply(b"x"), "the task ended and closed the socket");
        sleep(HOUR).await;
        assert!(server.try_request().is_none(), "kick 3 is never sent");
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_cancelled_while_waiting_for_a_login_sends_no_login() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        drop(session.link());
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
        sleep_until(start + secs(3)).await;
        // The next attempt is at 5 s, before this deadline.
        let call = run(&session, "kick 3", Duration::MAX);
        sleep_until(start + secs(4)).await;
        call.abort();
        drop(session);
        sleep(HOUR).await;
        assert!(
            server.try_request().is_none(),
            "no login after the last handle"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_no_login_can_serve_does_not_hold_the_task() {
        let (session, mut server) = session("test");
        let start = Instant::now();
        drop(session.link());
        assert_eq!(server.request().await.bytes, LOGIN_TEST);
        sleep_until(start + secs(3)).await;
        // The next attempt is at 5 s, after this deadline.
        let call = run(&session, "players", secs(1));
        drop(session);
        assert_eq!(call.await.unwrap(), Err(Error::Timeout));
        assert_eq!(start.elapsed(), secs(4));
        sleep(HOUR).await;
        assert!(
            server.try_request().is_none(),
            "no login after the last handle"
        );
    }

    #[test]
    fn a_start_outside_a_runtime_does_not_break_later_starts() {
        let (session, mut server) = session("test");
        let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.link()));
        assert!(first.is_err(), "spawn needs a runtime");
        // A poisoned lock would make the next start panic. A lost task would send no login.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        runtime.block_on(async {
            drop(session.link());
            assert_eq!(server.request().await.bytes, LOGIN_TEST);
        });
    }
}
