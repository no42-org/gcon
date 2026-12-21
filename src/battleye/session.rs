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

/// One login attempt: name lookup, login packets and answer.
const LOGIN_WAIT: Duration = Duration::from_secs(2);
/// The wait for the answer to one login packet before the attempt sends it again.
const LOGIN_RESEND: Duration = Duration::from_secs(1);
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
/// handles live on, commands return `Error::Timeout` at once and `Events::next`
/// never returns.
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
        // is gone. Then the command finds no task and fails.
        answer.await.unwrap_or(Ok(()))
    }

    /// Runs one command, waiting for the task's next login when no session is up.
    /// `deadline` counts from this call and covers that wait.
    /// `Reply::BadPassword` once the server has refused the password, then without sending.
    /// `Error::Timeout` when the login or the command gets no complete answer in time,
    /// and at once when the task is gone with its runtime.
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
        match timeout_at(by, answer).await {
            Ok(Ok(answer)) => answer,
            // The deadline passed, or the job was dropped unanswered. The task drops
            // the job of a live caller only at that caller's deadline. Otherwise the
            // task is gone with its runtime, and nothing can answer.
            Ok(Err(_)) | Err(_) => Err(Error::Timeout),
        }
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
    /// The login packet goes out again every `LOGIN_RESEND` without an answer, so one
    /// lost datagram does not cost the attempt.
    /// A refusal closes the event streams. Any other failure makes the next attempt
    /// due `LOGIN_RETRY` after the start of this one, and an `Error::Io` is kept for
    /// the jobs until then.
    async fn log_in(&mut self) {
        let start = Instant::now();
        let at = start + LOGIN_WAIT;
        let attempt = async {
            let socket = self.network.open(&self.host, self.port).await?;
            let mut connection = Connection::new(socket, self.lines.clone());
            let login = packet::login(&self.password);
            loop {
                connection.socket.send(&login).await?;
                let resend_at = Instant::now() + LOGIN_RESEND;
                while let Some(packet) = connection.read(resend_at).await? {
                    if let Packet::Login(accepted) = packet {
                        return Ok(accepted.then_some(connection));
                    }
                }
                if resend_at >= at {
                    return Err(Error::Timeout);
                }
            }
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
    /// One mark per message number delivered since the last accepted login answer.
    /// Delivering a number clears the mark 128 ahead, so a repeat is known for the
    /// next 127 messages.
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
    /// Drops what does not decode. Returns any other packet. An accepted login
    /// answer clears the message marks.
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
            Ok(packet) => {
                // The server starts a session anew with every login packet it takes,
                // also a second one of the same attempt, and then counts its
                // messages from 0 again. The old marks would hide the new messages.
                if packet == Packet::Login(true) {
                    self.delivered = [false; 256];
                }
                Ok(Some(packet))
            }
            // UDP delivers noise and damaged datagrams.
            Err(_) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests;
