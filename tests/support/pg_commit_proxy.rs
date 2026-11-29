//! Test-only PostgreSQL v3 fault relay. Never logs auth, SQL, or parameters.
use serde::Serialize;
use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

#[derive(Clone, Copy)]
pub enum Fault {
    BeforeCommit,
    AfterCommit,
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize)]
pub struct Metrics {
    pub commit_requests: usize,
    pub commit_confirmations: usize,
    pub withheld_requests: usize,
    pub withheld_confirmations: usize,
    pub forwarded_confirmations: usize,
    pub active_inserts: usize,
    pub generation_inserts: usize,
    pub generation_deletes: usize,
    pub point_inserts: usize,
    pub active_updates: usize,
    pub fault_backend_pid: Option<i32>,
}
#[derive(Default)]
struct State {
    armed: Option<Fault>,
    metrics: Metrics,
}
pub struct Proxy {
    pub addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}
impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Proxy {
    pub async fn start(upstream: SocketAddr) -> Self {
        assert!(upstream.ip().is_loopback(), "owned loopback fixture only");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            let mut sessions = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((client, _)) = accepted else { break };
                        let state = shared.clone();
                        sessions.spawn(async move { let _ = relay(client, upstream, state).await; });
                    }
                    _ = sessions.join_next(), if !sessions.is_empty() => {}
                }
            }
        });
        Self { addr, state, task }
    }
    pub fn arm(&self, fault: Fault) {
        self.state.lock().unwrap().armed = Some(fault);
    }
    pub fn metrics(&self) -> Metrics {
        self.state.lock().unwrap().metrics.clone()
    }
}
async fn payload<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Vec<u8>> {
    let length = reader.read_u32().await? as usize;
    if !(4..=16 * 1024 * 1024).contains(&length) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length - 4];
    reader.read_exact(&mut body).await?;
    Ok(body)
}
fn cstring(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = bytes.iter().position(|b| *b == 0)?;
    Some((&bytes[..end], &bytes[end + 1..]))
}
// Fixed classifications only; query text and bound values are never retained.
fn classify(sql: &[u8]) -> u8 {
    if sql.starts_with(b"INSERT INTO public.taskloom_pgvector_generations") {
        1
    } else if sql.starts_with(b"INSERT INTO public.taskloom_pgvector_points") {
        2
    } else if sql.starts_with(b"UPDATE public.taskloom_pgvector_active") {
        3
    } else if sql.starts_with(b"INSERT INTO public.taskloom_pgvector_active") {
        4
    } else if sql.starts_with(b"DELETE FROM public.taskloom_pgvector_generations") {
        5
    } else {
        0
    }
}
async fn relay(
    mut client: TcpStream,
    upstream: SocketAddr,
    state: Arc<Mutex<State>>,
) -> io::Result<()> {
    let mut server = TcpStream::connect(upstream).await?;
    let startup = payload(&mut client).await?;
    if startup.get(..4) != Some(&196608_u32.to_be_bytes()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    server.write_u32((startup.len() + 4) as u32).await?;
    server.write_all(&startup).await?;
    let (mut cr, mut cw) = client.into_split();
    let (mut sr, mut sw) = server.into_split();
    let pid = Arc::new(Mutex::new(None));
    let front_pid = pid.clone();
    let front_state = state.clone();
    let frontend = async move {
        let mut statements: HashMap<Vec<u8>, u8> = HashMap::new();
        let mut portals: HashMap<Vec<u8>, u8> = HashMap::new();
        loop {
            let tag = cr.read_u8().await?;
            let body = payload(&mut cr).await?;
            let mut kind = 0;
            if tag == b'P' {
                if let Some((name, rest)) = cstring(&body) {
                    if let Some((sql, _)) = cstring(rest) {
                        statements.insert(name.to_vec(), classify(sql));
                    }
                }
            } else if tag == b'B' {
                if let Some((portal, rest)) = cstring(&body) {
                    if let Some((statement, _)) = cstring(rest) {
                        portals.insert(portal.to_vec(), *statements.get(statement).unwrap_or(&0));
                    }
                }
            } else if tag == b'E' {
                if let Some((portal, _)) = cstring(&body) {
                    kind = *portals.get(portal).unwrap_or(&0);
                }
            } else if tag == b'Q' {
                kind = classify(&body);
            }
            let stop = {
                let mut state = front_state.lock().unwrap();
                match kind {
                    1 => state.metrics.generation_inserts += 1,
                    2 => state.metrics.point_inserts += 1,
                    3 => state.metrics.active_updates += 1,
                    4 => state.metrics.active_inserts += 1,
                    5 => state.metrics.generation_deletes += 1,
                    _ => {}
                }
                let commit = tag == b'Q' && body == b"COMMIT\0";
                if commit {
                    state.metrics.commit_requests += 1;
                }
                if commit && matches!(state.armed, Some(Fault::BeforeCommit)) {
                    state.armed = None;
                    state.metrics.withheld_requests += 1;
                    state.metrics.fault_backend_pid = *front_pid.lock().unwrap();
                    true
                } else {
                    false
                }
            };
            if stop {
                return Ok::<(), io::Error>(());
            }
            sw.write_u8(tag).await?;
            sw.write_u32((body.len() + 4) as u32).await?;
            sw.write_all(&body).await?;
        }
    };
    let backend = async move {
        loop {
            let tag = sr.read_u8().await?;
            let body = payload(&mut sr).await?;
            if tag == b'K' && body.len() == 8 {
                *pid.lock().unwrap() = Some(i32::from_be_bytes(body[..4].try_into().unwrap()));
            }
            let stop = {
                let mut state = state.lock().unwrap();
                let commit = tag == b'C' && body == b"COMMIT\0";
                if commit {
                    state.metrics.commit_confirmations += 1;
                }
                if commit && matches!(state.armed, Some(Fault::AfterCommit)) {
                    state.armed = None;
                    state.metrics.withheld_confirmations += 1;
                    state.metrics.fault_backend_pid = *pid.lock().unwrap();
                    true
                } else {
                    if commit {
                        state.metrics.forwarded_confirmations += 1;
                    }
                    false
                }
            };
            if stop {
                return Ok::<(), io::Error>(());
            }
            cw.write_u8(tag).await?;
            cw.write_u32((body.len() + 4) as u32).await?;
            cw.write_all(&body).await?;
        }
    };
    tokio::select! { result = frontend => result, result = backend => result }
}
