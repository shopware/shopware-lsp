//! JSON-RPC 2.0 `Content-Length` transport and the ordered request dispatcher.
//!
//! * Incoming `Content-Length` frames are read asynchronously in arrival order;
//!   `$/cancelRequest` cancels queued and running requests before entering the
//!   queue (a request cancelled before or during execution answers `-32800`),
//!   client responses route directly back to waiting [`Connection::call`]s, and
//!   requests/notifications are enqueued for **one worker thread** so a
//!   `didChange` can never race a feature request;
//! * server-to-client requests and notifications are written by [`Connection`]
//!   through the same [`FrameSender`] as responses, so the client sees every
//!   frame in the order the worker produced it;
//! * the worker writes each response itself, as one complete frame handed to
//!   the output thread: a large result (completion lists reach tens of
//!   megabytes) is serialized once, written without a detour through the
//!   runtime, and freed on the worker while the output writes it;
//! * `exit` stops reading while letting previously queued work drain; end of
//!   input or `stop` cancels every queued and running request.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use crate::async_io::{AsyncInput, FrameSender, Input, Output};
use crate::context::{CancellationToken, RpcError, lock};

/// JSON-RPC 2.0 request/response identifier.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Id {
    Number(i64),
    String(String),
}

#[derive(Serialize)]
struct OutgoingRequest<'a> {
    jsonrpc: &'static str,
    method: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<&'a Value>,
}

#[derive(Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
}

#[derive(Serialize)]
struct OkResponse<'a> {
    jsonrpc: &'static str,
    id: &'a Id,
    result: &'a Value,
}

#[derive(Serialize)]
struct ErrorResponse<'a> {
    jsonrpc: &'static str,
    id: Option<&'a Id>,
    error: JsonRpcError,
}

/// Error of an outgoing call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    #[error("connection closed")]
    Closed,
    #[error("cancelled")]
    Cancelled,
    #[error("timed out")]
    Timeout,
    #[error("{0}")]
    Remote(RpcError),
    #[error("{0}")]
    Io(String),
}

/// The server-to-client half of a connection plus outgoing-call
/// bookkeeping. Usable from any thread.
pub(crate) struct Connection {
    /// The output, shared with response writing so everything the worker
    /// sends reaches the client in the order it was sent.
    frames: Mutex<Option<FrameSender>>,
    closed: AtomicBool,
    next_id: AtomicI64,
    pending: Mutex<HashMap<Id, Sender<Result<Value, CallError>>>>,
}

impl Connection {
    fn new() -> Self {
        Self {
            frames: Mutex::new(None),
            closed: AtomicBool::new(false),
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
        }
    }

    fn send_message(&self, method: &str, params: Value, id: Option<&Id>) -> Result<(), CallError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CallError::Closed);
        }
        let message = OutgoingRequest {
            jsonrpc: "2.0",
            method,
            id,
            params: (!params.is_null()).then_some(&params),
        };
        let frame = encode_frame(&message).map_err(|error| CallError::Io(error.to_string()))?;
        let frames = lock(&self.frames).clone();
        match frames {
            Some(frames) if frames.send(frame) => Ok(()),
            _ => Err(CallError::Closed),
        }
    }

    pub(crate) fn notify(&self, method: &str, params: impl Serialize) -> Result<(), CallError> {
        let params =
            serde_json::to_value(params).map_err(|error| CallError::Io(error.to_string()))?;
        self.send_message(method, params, None)
    }

    /// Sends a request and blocks until its response, cancellation or the
    /// optional timeout. Must not be called from an async task.
    pub(crate) fn call(
        &self,
        method: &str,
        params: impl Serialize,
        cancel: &CancellationToken,
        timeout: Option<Duration>,
    ) -> Result<Value, CallError> {
        if cancel.is_cancelled() {
            return Err(CallError::Cancelled);
        }
        let params =
            serde_json::to_value(params).map_err(|error| CallError::Io(error.to_string()))?;
        let id = Id::Number(self.next_id.fetch_add(1, Ordering::Relaxed));
        let (sender, receiver) = bounded(1);
        lock(&self.pending).insert(id.clone(), sender);
        if let Err(error) = self.send_message(method, params, Some(&id)) {
            lock(&self.pending).remove(&id);
            return Err(error);
        }
        // Poll the token instead of registering a cancel callback, so
        // long-lived tokens (the server lifecycle) do not accumulate one
        // callback per call.
        const POLL: Duration = Duration::from_millis(25);
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let result = loop {
            if cancel.is_cancelled() {
                break Err(CallError::Cancelled);
            }
            let mut wait = POLL;
            if let Some(deadline) = deadline {
                let now = Instant::now();
                if now >= deadline {
                    break Err(CallError::Timeout);
                }
                wait = wait.min(deadline - now);
            }
            match receiver.recv_timeout(wait) {
                Ok(result) => break result,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    break Err(CallError::Closed);
                }
            }
        };
        lock(&self.pending).remove(&id);
        result
    }

    fn route_response(&self, id: Id, body: Result<Value, RpcError>) {
        let Some(sender) = lock(&self.pending).remove(&id) else {
            return;
        };
        let _ = sender.try_send(body.map_err(CallError::Remote));
    }

    /// Marks the connection closed and fails pending calls.
    pub(crate) fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        lock(&self.pending).clear();
        lock(&self.frames).take();
    }
}

/// One queued request or notification.
pub(crate) struct Work {
    pub id: Option<Id>,
    pub method: String,
    pub params: Value,
    pub cancel: CancellationToken,
}

/// Executes one unit of work; implemented by the server.
pub(crate) trait Handler: Send + Sync + 'static {
    /// Handles a request or notification. Notifications ignore the result.
    fn handle(&self, conn: &Arc<Connection>, work: &Work) -> Result<Value, RpcError>;

    /// Lets the server move selected work off the ordered worker (CLI pull
    /// diagnostics). Returns the work back when it must run in order.
    fn offload(&self, dispatcher: &Arc<Dispatcher>, work: Work) -> Option<Work>;
}

/// Tracks queued and running requests so they can be cancelled, and
/// answers them.
pub(crate) struct Dispatcher {
    root: CancellationToken,
    requests: Mutex<HashMap<Id, CancellationToken>>,
    /// Where responses go; `None` before serving starts and after it ended.
    frames: Mutex<Option<FrameSender>>,
    conn: Arc<Connection>,
    handler: Arc<dyn Handler>,
}

impl Dispatcher {
    fn cancel_request(&self, params: Option<&Value>) {
        let Some(id) = params.and_then(|params| params.get("id")) else {
            return;
        };
        let Ok(id) = serde_json::from_value::<Id>(id.clone()) else {
            return;
        };
        if let Some(cancel) = lock(&self.requests).get(&id) {
            cancel.cancel();
        }
    }

    /// Runs one unit of work and answers requests.
    pub(crate) fn execute(&self, work: Work) {
        let result = if work.cancel.is_cancelled() && work.id.is_some() {
            Err(RpcError::cancelled())
        } else {
            self.handler.handle(&self.conn, &work)
        };
        if let Some(id) = &work.id {
            lock(&self.requests).remove(id);
            match result {
                Ok(value) => self.respond_ok(id, &value),
                Err(error) => self.respond_error(Some(id), error),
            }
        } else if let Err(error) = result {
            log::warn!("notification {:?} failed: {}", work.method, error.message);
        }
        work.cancel.cancel();
    }

    fn respond_ok(&self, id: &Id, result: &Value) {
        self.send_response(&OkResponse {
            jsonrpc: "2.0",
            id,
            result,
        });
    }

    fn respond_error(&self, id: Option<&Id>, error: RpcError) {
        self.send_response(&ErrorResponse {
            jsonrpc: "2.0",
            id,
            error: JsonRpcError {
                code: error.code,
                message: error.message,
            },
        });
    }

    /// Writes `response` as one frame. The caller drops it afterwards, so a
    /// large result is freed while the output thread writes it.
    fn send_response(&self, response: &impl Serialize) {
        let frame = match encode_frame(response) {
            Ok(frame) => frame,
            Err(error) => {
                log::warn!("encode a response: {error}");
                return;
            }
        };
        let frames = lock(&self.frames).clone();
        if let Some(frames) = frames {
            frames.send(frame);
        }
    }
}

/// One message with its `Content-Length` header.
fn encode_frame(message: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    let body = serde_json::to_vec(message)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut frame = Vec::with_capacity(header.len() + body.len());
    frame.extend_from_slice(header.as_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Reads one `Content-Length`-framed payload. Returns `Ok(None)` on clean EOF.
async fn read_frame(reader: &mut BufReader<AsyncInput>) -> io::Result<Option<Vec<u8>>> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    let mut saw_header = false;
    loop {
        line.clear();
        let read = reader.read_line(&mut line).await?;
        if read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if !saw_header {
                continue;
            }
            break;
        }
        saw_header = true;
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = content_length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing or invalid Content-Length header",
        ));
    };
    let mut body = vec![0u8; length];
    match reader.read_exact(&mut body).await {
        Ok(_) => Ok(Some(body)),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

/// Dispatches one decoded JSON-RPC frame in arrival order. Returns `true`
/// when `exit` has been queued and the reader should stop.
fn dispatch_frame(
    body: &[u8],
    dispatcher: &Arc<Dispatcher>,
    conn: &Arc<Connection>,
    queue: &Sender<Work>,
    exited: &AtomicBool,
) -> bool {
    let message: Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(error) => {
            dispatcher.respond_error(None, RpcError::new(-32700, format!("parse error: {error}")));
            return false;
        }
    };
    let Some(mut object) = message.as_object().cloned() else {
        dispatcher.respond_error(None, RpcError::new(-32600, "invalid JSON-RPC message"));
        return false;
    };
    if let Some(method_value) = object.remove("method") {
        let Some(method) = method_value.as_str().map(str::to_owned) else {
            dispatcher.respond_error(None, RpcError::new(-32600, "method must be a string"));
            return false;
        };
        let id = match object.remove("id") {
            None | Some(Value::Null) => None,
            Some(raw) => match serde_json::from_value::<Id>(raw) {
                Ok(id) => Some(id),
                Err(_) => {
                    dispatcher.respond_error(None, RpcError::new(-32600, "invalid request id"));
                    return false;
                }
            },
        };
        let params = object.remove("params");
        if method == "$/cancelRequest" {
            dispatcher.cancel_request(params.as_ref());
            return false;
        }
        let is_exit = method == "exit";
        if is_exit {
            exited.store(true, Ordering::Release);
        }
        let cancel = dispatcher.root.child();
        if let Some(id) = &id {
            lock(&dispatcher.requests).insert(id.clone(), cancel.clone());
        }
        let work = Work {
            id: id.clone(),
            method,
            params: params.unwrap_or(Value::Null),
            cancel,
        };
        // Enqueued synchronously: the worker sees messages in arrival order
        // and answers requests itself (`Dispatcher::execute`).
        if queue.send(work).is_err()
            && let Some(id) = id
        {
            lock(&dispatcher.requests).remove(&id);
            dispatcher.respond_error(Some(&id), RpcError::cancelled());
        }
        return is_exit;
    }

    // Response to a server-to-client request.
    if let Some(raw_id) = object.remove("id")
        && let Ok(id) = serde_json::from_value::<Id>(raw_id)
    {
        if let Some(error) = object.remove("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603) as i32;
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("remote error")
                .to_owned();
            conn.route_response(id, Err(RpcError::new(code, message)));
            return false;
        }
        let result = object.remove("result").unwrap_or(Value::Null);
        conn.route_response(id, Ok(result));
        return false;
    }

    dispatcher.respond_error(None, RpcError::new(-32600, "invalid JSON-RPC message"));
    false
}

async fn read_loop(
    reader: AsyncInput,
    dispatcher: Arc<Dispatcher>,
    conn: Arc<Connection>,
    queue: Sender<Work>,
    exited: Arc<AtomicBool>,
) {
    let mut reader = BufReader::new(reader);
    loop {
        match read_frame(&mut reader).await {
            Ok(Some(body)) => {
                if dispatch_frame(&body, &dispatcher, &conn, &queue, &exited) {
                    break;
                }
            }
            Ok(None) => break,
            Err(error) => {
                log::warn!("read LSP frame: {error}");
                break;
            }
        }
    }
}

/// Serves one connection on blocking streams, on a runtime of its own, until
/// the client disconnects or sends `exit`. Returns after every queued and
/// running request finished.
pub(crate) fn serve_blocking(
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    handler: Arc<dyn Handler>,
    on_connect: impl FnOnce(&Arc<Connection>),
) -> Arc<Connection> {
    let executor = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("lsp-io")
        .enable_all()
        .build()
        .expect("build LSP I/O runtime");
    let conn = executor.block_on(serve(
        Input::Blocking(Box::new(input)),
        Output::Blocking(Box::new(output)),
        handler,
        on_connect,
        std::future::pending(),
    ));
    // The input thread may still block in a read the client never ends.
    executor.shutdown_background();
    conn
}

/// Serves one connection until the client disconnects, sends `exit`, or
/// `stop` completes. Returns after every queued and running request
/// finished and the output was written.
pub(crate) async fn serve(
    input: Input,
    output: Output,
    handler: Arc<dyn Handler>,
    on_connect: impl FnOnce(&Arc<Connection>),
    stop: impl Future<Output = ()>,
) -> Arc<Connection> {
    let conn = Arc::new(Connection::new());
    on_connect(&conn);
    let (reader, frames, output_done) = match crate::async_io::connect(input, output) {
        Ok(connected) => connected,
        Err(error) => {
            log::warn!("connect the streams: {error}");
            conn.close();
            return conn;
        }
    };
    *lock(&conn.frames) = Some(frames.clone());
    let dispatcher = Arc::new(Dispatcher {
        root: CancellationToken::new(),
        requests: Mutex::new(HashMap::new()),
        frames: Mutex::new(Some(frames.clone())),
        conn: conn.clone(),
        handler,
    });
    let (queue_sender, queue) = unbounded::<Work>();
    let (stop_sender, stop_worker) = bounded::<()>(1);
    let worker = {
        let dispatcher = dispatcher.clone();
        thread::Builder::new()
            .name("lsp-worker".into())
            .spawn(move || run_worker(&dispatcher, &queue, &stop_worker))
    };
    let worker = match worker {
        Ok(worker) => worker,
        Err(error) => {
            log::warn!("start the worker: {error}");
            conn.close();
            lock(&dispatcher.frames).take();
            drop(frames);
            output_done.wait().await;
            return conn;
        }
    };
    let exited = Arc::new(AtomicBool::new(false));
    let reader_task = read_loop(
        reader,
        dispatcher.clone(),
        conn.clone(),
        queue_sender,
        exited.clone(),
    );
    let stopped = tokio::select! {
        () = reader_task => false,
        () = stop => true,
    };
    // Drop our local sender handle so the output finishes once the worker
    // drains and clears `dispatcher.frames` / `conn.frames`.
    drop(frames);
    // Serving ended and the queue is closed. After `exit` the worker runs
    // what came before it, in order, and stops at the closed queue. The end
    // of input or a stop cancels everything still queued or running
    // instead, as nobody waits for those answers.
    if stopped || !exited.load(Ordering::Acquire) {
        conn.close();
        dispatcher.root.cancel();
        let _ = stop_sender.try_send(());
    }
    // The output ends once the worker's frame sender is gone too.
    let joined = {
        let dispatcher = dispatcher.clone();
        let conn = conn.clone();
        tokio::task::spawn_blocking(move || {
            let _ = worker.join();
            conn.close();
            dispatcher.root.cancel();
            lock(&dispatcher.frames).take();
        })
    };
    let _ = joined.await;
    output_done.wait().await;
    conn
}

fn run_worker(dispatcher: &Arc<Dispatcher>, queue: &Receiver<Work>, stop: &Receiver<()>) {
    loop {
        if dispatcher.root.is_cancelled() {
            // Queued requests still get an answer (cancelled); queued
            // notifications are dropped.
            while let Ok(work) = queue.try_recv() {
                if work.id.is_some() {
                    dispatcher.execute(work);
                }
            }
            return;
        }
        let work = select! {
            recv(queue) -> work => match work {
                Ok(work) => work,
                Err(_) => return,
            },
            recv(stop) -> _ => return,
        };
        if let Some(work) = dispatcher.handler.offload(dispatcher, work) {
            dispatcher.execute(work);
        }
    }
}
