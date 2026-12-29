mod http;
pub mod lockfile;
pub mod state;
pub mod telemetry;
mod ws;

use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

use crate::config::ProjectConfig;
use crate::constants;
use lockfile::CompanionLockfile;
use state::CompanionState;

#[derive(Debug)]
pub enum CompanionStartError {
    AddrInUse { port: u16 },
    Other(String),
}

impl CompanionStartError {
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::AddrInUse { .. } => {
                Some("another `rogrid dev` may be running, or pass `--port <port>`")
            }
            Self::Other(_) => None,
        }
    }
}

impl fmt::Display for CompanionStartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddrInUse { port } => {
                write!(
                    f,
                    "port {port} is already in use — Studio Companion not started"
                )
            }
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for CompanionStartError {}

#[derive(Clone)]
struct AppContext {
    port: u16,
    state: Arc<CompanionState>,
    ws_limit: Arc<Semaphore>,
    shutdown_rx: watch::Receiver<bool>,
}

pub struct CompanionServer {
    port: u16,
    project_root: PathBuf,
    lockfile_path: PathBuf,
    lockfile: CompanionLockfile,
    state: Arc<CompanionState>,
    shutdown_tx: watch::Sender<bool>,
    server_thread: Option<JoinHandle<()>>,
}

impl CompanionServer {
    pub fn start(
        project_root: &Path,
        config: &ProjectConfig,
        requested_port: u16,
    ) -> Result<Self, CompanionStartError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], requested_port));
        let std_listener = StdTcpListener::bind(addr).map_err(|err| {
            if err.kind() == io::ErrorKind::AddrInUse {
                CompanionStartError::AddrInUse {
                    port: requested_port,
                }
            } else {
                CompanionStartError::Other(format!(
                    "failed to bind companion server on 127.0.0.1:{requested_port}: {err}"
                ))
            }
        })?;
        std_listener.set_nonblocking(true).map_err(|err| {
            CompanionStartError::Other(format!("failed to configure companion listener: {err}"))
        })?;

        let actual_port = std_listener
            .local_addr()
            .map_err(|err| {
                CompanionStartError::Other(format!("failed to read bound companion port: {err}"))
            })?
            .port();

        let canonical_root = lockfile::canonical_project_root(project_root);
        let state = Arc::new(CompanionState::new(canonical_root.clone(), config));

        let lockfile = CompanionLockfile {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            port: actual_port,
            pid: std::process::id(),
            project: config.project.name.clone(),
            project_root: canonical_root,
            places: config.places.keys().cloned().collect(),
        };
        let lockfile_path = project_root
            .join(config.out_dir_path())
            .join(constants::COMPANION_LOCKFILE_NAME);
        lockfile
            .write_to(project_root, &lockfile_path)
            .map_err(|err| {
                CompanionStartError::Other(format!(
                    "failed to write `{}`: {err}",
                    lockfile_path.display()
                ))
            })?;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rogrid-companion")
            .enable_io()
            .enable_time()
            .build()
            .map_err(|err| {
                CompanionStartError::Other(format!("failed to start companion runtime: {err}"))
            })?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let http_limit = Arc::new(Semaphore::new(constants::COMPANION_MAX_CONNECTIONS));
        let ctx = AppContext {
            port: actual_port,
            state: Arc::clone(&state),
            ws_limit: Arc::new(Semaphore::new(constants::COMPANION_MAX_CONNECTIONS)),
            shutdown_rx: shutdown_rx.clone(),
        };

        let server_thread = thread::spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else {
                    return;
                };
                let app = http::build_router(ctx);
                let mut wait_shutdown = shutdown_rx.clone();
                let mut conn_tasks: JoinSet<()> = JoinSet::new();

                loop {
                    while conn_tasks.try_join_next().is_some() {}

                    let accepted = tokio::select! {
                        _ = wait_shutdown.wait_for(|&v| v) => break,
                        res = listener.accept() => res,
                    };

                    let Ok((stream, _addr)) = accepted else {
                        continue;
                    };

                    let Ok(http_permit) = Arc::clone(&http_limit).try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };

                    let service = TowerToHyperService::new(app.clone());
                    let mut conn_shutdown = shutdown_rx.clone();

                    conn_tasks.spawn(async move {
                        let _permit = http_permit;
                        let io = TokioIo::new(stream);
                        let mut builder = http1::Builder::new();
                        builder
                            .timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(
                                constants::COMPANION_HEADER_READ_TIMEOUT_SECS,
                            ))
                            .max_buf_size(constants::COMPANION_MAX_HEADER_BYTES);
                        let conn = builder.serve_connection(io, service).with_upgrades();
                        tokio::pin!(conn);

                        tokio::select! {
                            _ = &mut conn => {}
                            _ = wait_for_shutdown(&mut conn_shutdown) => {
                                conn.as_mut().graceful_shutdown();
                                let _ = tokio::time::timeout(
                                    Duration::from_secs(constants::COMPANION_SHUTDOWN_TIMEOUT_SECS),
                                    &mut conn,
                                )
                                .await;
                            }
                        }
                    });
                }

                let drain = async { while conn_tasks.join_next().await.is_some() {} };
                if tokio::time::timeout(
                    Duration::from_secs(constants::COMPANION_SHUTDOWN_TIMEOUT_SECS),
                    drain,
                )
                .await
                .is_err()
                {
                    conn_tasks.abort_all();
                }
            });
            runtime.shutdown_timeout(Duration::from_secs(
                constants::COMPANION_SHUTDOWN_TIMEOUT_SECS,
            ));
        });

        Ok(Self {
            port: actual_port,
            project_root: project_root.to_path_buf(),
            lockfile_path,
            lockfile,
            state,
            shutdown_tx,
            server_thread: Some(server_thread),
        })
    }

    pub fn sync_lockfile(&mut self, config: &ProjectConfig) {
        let new_path = self
            .project_root
            .join(config.out_dir_path())
            .join(constants::COMPANION_LOCKFILE_NAME);
        let updated = CompanionLockfile {
            protocol_version: constants::COMPANION_PROTOCOL_VERSION,
            port: self.port,
            pid: self.lockfile.pid,
            project: config.project.name.clone(),
            project_root: self.lockfile.project_root.clone(),
            places: config.places.keys().cloned().collect(),
        };
        if new_path == self.lockfile_path && updated == self.lockfile {
            return;
        }
        if new_path != self.lockfile_path {
            self.lockfile.remove_if_owned(&self.lockfile_path);
        }
        if updated.write_to(&self.project_root, &new_path).is_ok() {
            self.lockfile_path = new_path;
            self.lockfile = updated;
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn state(&self) -> &Arc<CompanionState> {
        &self.state
    }

    pub fn shutdown(&mut self) {
        self.lockfile.remove_if_owned(&self.lockfile_path);
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.server_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CompanionServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|&v| v).await;
}
