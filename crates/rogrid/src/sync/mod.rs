//! Plan Studio sync independently of compilation and supervise only the selected servers.

mod plan;
mod process;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::sync::Arc;
use std::thread::{self, ThreadId};
use std::time::Duration;

use crate::config::ProjectConfig;
use crate::constants;
pub(crate) use plan::{Options, Target, Warning};
use process::Process;

pub(crate) struct Exit {
    pub place: Option<String>,
    pub status: io::Result<ExitStatus>,
    pub output: String,
    monitor: ThreadId,
}

struct Running {
    target: Target,
    process: Process,
}

pub(crate) struct Manager {
    running: BTreeMap<Option<String>, Running>,
    failed: BTreeMap<Option<String>, Target>,
    notify: Arc<dyn Fn(Exit) + Send + Sync>,
    warnings: Vec<Warning>,
}

impl Manager {
    pub fn new(notify: impl Fn(Exit) + Send + Sync + 'static) -> Self {
        Self {
            running: BTreeMap::new(),
            failed: BTreeMap::new(),
            notify: Arc::new(notify),
            warnings: Vec::new(),
        }
    }

    pub fn active(&self) -> impl Iterator<Item = &Target> {
        self.running.values().map(|r| &r.target)
    }

    pub fn reconcile(
        &mut self,
        root: &Path,
        config: &ProjectConfig,
        options: &Options,
        companion: Option<u16>,
    ) -> (bool, Vec<&Warning>) {
        self.apply(options.plan(root, config, companion), |target| {
            let mut command = Command::new(target.tool.as_str());
            command
                .current_dir(root)
                .arg("serve")
                .arg(&target.project_file)
                .arg("--port")
                .arg(target.port.to_string());
            command
        })
    }

    fn apply(
        &mut self,
        plan: plan::Plan,
        command: impl Fn(&Target) -> Command,
    ) -> (bool, Vec<&Warning>) {
        let mut warnings = plan.warnings;
        // Stop all obsolete servers first so even two places swapping ports can rebind.
        let desired: BTreeMap<_, _> = plan.targets.iter().map(|t| (&t.place, t)).collect();
        // A save with an unchanged target must not relaunch a crashed or blocked server.
        self.failed
            .retain(|key, target| desired.get(key).copied() == Some(target));
        let mut stopped_ports = BTreeSet::new();
        for (_, old) in self
            .running
            .extract_if(.., |key, r| desired.get(key).copied() != Some(&r.target))
        {
            stopped_ports.insert(old.target.port);
            old.process.stop();
        }

        let mut changed = !stopped_ports.is_empty();
        for target in plan.targets {
            if self.running.contains_key(&target.place) || self.failed.contains_key(&target.place) {
                continue;
            }
            if let Err(err) = check_port(target.port, stopped_ports.contains(&target.port)) {
                let port = target.port;
                let label = target
                    .place
                    .as_deref()
                    .map(|name| format!(" for `{name}`"))
                    .unwrap_or_default();
                warnings.push(Warning {
                    message: if err.kind() == io::ErrorKind::AddrInUse {
                        format!("skipping sync{label}: port {port} is already in use")
                    } else {
                        format!("skipping sync{label}: could not bind port {port}: {err}")
                    },
                    hint: Some("free the port and restart `rogrid dev`, or choose another `sync_port` or `--sync-port`".into()),
                });
                self.failed.insert(target.place.clone(), target);
                continue;
            }
            let notify = Arc::clone(&self.notify);
            let place = target.place.clone();
            let tool = target.tool.as_str();
            match Process::spawn(command(&target), move |status, output| {
                notify(Exit {
                    place,
                    status,
                    output,
                    monitor: thread::current().id(),
                });
            }) {
                Ok(process) => {
                    self.running
                        .insert(target.place.clone(), Running { target, process });
                    changed = true;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    warnings.push(Warning {
                        message: format!("could not find `{tool}` on PATH; Studio sync is disabled"),
                        hint: Some(format!("install it with `rokit add --global {tool}-rbx/{tool}` or run `rogrid dev --no-sync`")),
                    });
                    break;
                }
                Err(err) => warnings.push(Warning {
                    message: format!(
                        "could not start `{tool} serve` on port {}: {err}",
                        target.port
                    ),
                    hint: None,
                }),
            }
        }

        let previous = std::mem::replace(&mut self.warnings, warnings);
        (
            changed,
            self.warnings
                .iter()
                .filter(|w| !previous.contains(w))
                .collect(),
        )
    }

    pub fn exited(&mut self, exit: &Exit) -> Option<Target> {
        // An exit may already be queued when a rebuild replaces this place.
        if self.running.get(&exit.place)?.process.id() != exit.monitor {
            return None;
        }
        let running = self.running.remove(&exit.place)?;
        running.process.stop();
        self.failed
            .insert(exit.place.clone(), running.target.clone());
        Some(running.target)
    }
}

// Argon can silently move to the next port. Probe both loopbacks before launch,
// allowing machines where only one address family is available.
fn check_port(port: u16, restarting: bool) -> io::Result<()> {
    let mut retries = if restarting {
        constants::SYNC_PORT_RELEASE_RETRIES
    } else {
        0
    };
    loop {
        let ipv4 = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map(drop);
        let ipv6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).map(drop);
        let busy = [ipv4.as_ref(), ipv6.as_ref()]
            .into_iter()
            .any(|result| result.is_err_and(|e| e.kind() == io::ErrorKind::AddrInUse));
        if !busy {
            return ipv4.or(ipv6);
        }
        if retries == 0 {
            return Err(io::ErrorKind::AddrInUse.into());
        }
        // A shim may release its socket just after its process group stops.
        retries -= 1;
        thread::sleep(Duration::from_millis(constants::SYNC_PORT_RELEASE_RETRY_MS));
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        for running in std::mem::take(&mut self.running).into_values() {
            running.process.stop();
        }
    }
}

#[cfg(test)]
mod tests;
