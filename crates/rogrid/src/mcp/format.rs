use crate::{
    companion::{state::*, telemetry::*},
    compiler::ProjectSchema,
    config::ProjectConfig,
    constants::*,
};
use serde_json::Value;
use std::fmt::Write as _;

fn number(n: usize, label: &str) -> String {
    format!("{n} {label}{}", if n == 1 { "" } else { "s" })
}
fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}
fn names(players: &[Player]) -> String {
    players
        .iter()
        .map(|p| safe(&p.name))
        .collect::<Vec<_>>()
        .join(", ")
}
fn loc(l: &Location) -> String {
    format!("{}:{}", safe(&l.file), l.line)
}
fn sync(s: Option<SyncInfo>) -> String {
    s.map_or("sync off".into(), |s| {
        format!("{} on {}", s.tool.as_str(), s.port)
    })
}
fn ids(ids: &[u64]) -> String {
    let mut sorted = ids.to_owned();
    sorted.sort_unstable();
    format!("{sorted:?}")
}
fn session_counts(s: &[StudioSession], all: bool) -> String {
    let mut parts = vec![];
    for mode in COMPANION_ALLOWED_MODES {
        let n = s.iter().filter(|s| s.mode == *mode).count();
        if all || n > 0 {
            parts.push(format!("{n} {mode}"));
        }
    }
    if parts.is_empty() {
        "no connected sessions. Open Studio and connect the Companion.".into()
    } else {
        parts.join(", ")
    }
}
pub fn format_diagnostic_line(d: &DiagnosticEntry) -> String {
    let mut line = d.file.as_deref().map(safe).unwrap_or_default();
    for n in [d.line, d.column].into_iter().flatten() {
        write!(line, ":{n}").unwrap();
    }
    if !line.is_empty() {
        line.push(' ');
    }
    format!(
        "{line}[{}] {}",
        safe(&d.code),
        safe(&sanitize_text(&d.message))
    )
}
pub fn offline(cfg: ProjectConfig) -> String {
    let mut lines = vec![format!(
        "{}: rogrid dev is offline. Start rogrid dev in this project to read Play data.",
        safe(&cfg.project.name)
    )];
    if !cfg.project.place_ids.is_empty() {
        lines.push(format!("Place IDs: {}", ids(&cfg.project.place_ids)));
    }
    for (name, p) in cfg.places {
        lines.push(format!(
            "{}: groups [{}], IDs {}",
            safe(&name),
            safe(&p.groups.join(", ")),
            ids(&p.place_ids)
        ));
    }
    lines.join("\n")
}
fn failed(good: Option<u64>) -> String {
    let msg = good.map_or("No successful build yet.".into(), |n| {
        format!("Latest successful build is {n}.")
    });
    format!("BUILD FAILED: {msg} Fix the build errors before retesting.")
}
fn header(run: &RunSummary, good: Option<u64>, error: bool) -> Vec<String> {
    let stopped = run.phase != "playing";
    let elapsed = time(run.at_ms);
    let mut head = if run.phase == "disconnected" {
        format!(
            "Play disconnected at {elapsed}. Showing the last received data. The end may be incomplete."
        )
    } else if stopped {
        format!("stopped at {elapsed}, last Play session")
    } else {
        let n = run.players.len();
        let mut s = format!("playing for {elapsed}, {}", number(n, "player"));
        if n > 0 {
            write!(s, " ({}", names(&run.players[..n.min(MCP_INLINE_ITEMS)])).unwrap();
            if n > MCP_INLINE_ITEMS {
                write!(s, ", +{} more", n - MCP_INLINE_ITEMS).unwrap();
            }
            s.push(')');
        }
        if run.players_partial {
            s.push_str(" (partial roster)");
        }
        s
    };
    let rev = run
        .build_revision
        .map_or("unknown".into(), |n| n.to_string());
    if run.phase == "disconnected" {
        write!(head, " Build {rev}").unwrap();
    } else {
        write!(head, ", build {rev}").unwrap();
    }
    if run.freshness == "latest" && !error {
        head.push_str(" (latest)");
    }
    let mut lines = vec![head];
    if error {
        lines.push(failed(good));
    }
    let action = if stopped {
        "Press Play"
    } else {
        "Stop and press Play"
    };
    if run.build_mixed {
        lines.push("OUT OF DATE: Studio loaded files from different builds. Stop, finish syncing and press Play.".into());
    } else if run.freshness == "outdated" {
        let subject = if stopped {
            "Last Play used"
        } else {
            "Play uses"
        };
        lines.push(if let (Some(n),Some(latest))=(run.build_revision,good){format!("OUT OF DATE: {subject} build {n}. Latest build is {latest}. {action} to test it.")}
            else{format!("OUT OF DATE: This run uses another build. {action} to test the latest code.")});
    } else if run.freshness == "unknown" {
        lines.push("Build freshness unknown. Sync a dev build and press Play.".into());
    }
    if run.dropped.any() || run.missing_batches > 0 || run.totals.evicted_groups > 0 {
        lines.push(format!("Some activity was dropped. {} missing batches, {} expired groups, {} normal, {} problems, {} logs, {} state.",run.missing_batches,run.totals.evicted_groups,run.dropped.normal,run.dropped.problems,run.dropped.logs,run.dropped.state));
    }
    lines
}
fn empty(run: &RunSummary) -> &'static str {
    if run.dropped.any() || run.missing_batches > 0 || run.totals.evicted_groups > 0 {
        "No retained problems. Some activity was dropped."
    } else {
        "No problems in this Play session."
    }
}
pub fn status(mut s: StatusResponse) -> String {
    let c = &mut s.compile;
    let err = c.status == "error";
    let mut line = format!(
        "{}: build {} {}",
        safe(&s.project),
        c.revision,
        if err { "failed" } else { &c.status }
    );
    if err || c.warning_count > 0 {
        write!(
            line,
            ", {}, {}",
            number(c.error_count, "error"),
            number(c.warning_count, "warning")
        )
        .unwrap();
    }
    line.push_str(", ");
    line.push_str(&if s.is_multi_place {
        number(s.places.len(), "place")
    } else {
        sync(s.sync)
    });
    let mut lines = vec![line];
    c.diagnostics.sort_by(|a, b| {
        (&a.severity, &a.file, a.line, a.column, &a.code, &a.message).cmp(&(
            &b.severity,
            &b.file,
            b.line,
            b.column,
            &b.code,
            &b.message,
        ))
    });
    lines.extend(c.diagnostics.iter().map(format_diagnostic_line));
    if err && s.live.is_empty() {
        lines.push(failed(s.last_good_revision));
    }
    if !s.project_place_ids.is_empty() {
        lines.push(format!("Place IDs: {}", ids(&s.project_place_ids)));
    }
    let play = |place: Option<&str>, sessions: &[StudioSession]| {
        let mut lines = vec![];
        if sessions.iter().any(|e| {
            e.mode == "edit" && s.last_good_build.is_some() && e.build != s.last_good_build
        }) {
            lines.push("Edit has not synced the latest build yet.".into());
        }
        let waiting =
            "Play server connected. Waiting for the dev recorder. Sync a dev build and press Play.";
        if let Some(run) = s.live.iter().find(|r| r.place.as_deref() == place) {
            if run.awaiting_recorder {
                lines.push(waiting.into());
            }
            lines.extend(header(run, s.last_good_revision, err));
            let p = &run.problems;
            let mut groups = vec![];
            for (count, label) in [
                (p.errors, "error"),
                (p.rejected, "rejected"),
                (p.blocked, "blocked"),
                (p.warnings, "warning"),
            ] {
                if count > 0 {
                    groups.push(if matches!(label, "blocked" | "rejected") {
                        format!("{count} {label}")
                    } else {
                        number(count, label)
                    });
                }
            }
            lines.push(if groups.is_empty() {
                empty(run).into()
            } else {
                format!("{}. See rogrid_activity.", groups.join(", "))
            });
        } else if sessions.iter().any(|e| e.mode == "play_server") {
            lines.push(waiting.into());
        } else if !sessions.is_empty() || place.is_some() {
            lines.push(
                if place.is_some() {
                    "Play has not started."
                } else {
                    "Play has not started. Press Play in Studio."
                }
                .into(),
            );
        }
        lines
    };
    if s.is_multi_place {
        for p in &s.places {
            lines.push(format!(
                "{}: groups [{}], IDs {}, {}, {}",
                safe(&p.name),
                safe(&p.groups.join(", ")),
                ids(&p.place_ids),
                sync(p.sync),
                session_counts(&p.connected_sessions, true)
            ));
            lines.extend(
                play(Some(&p.name), &p.connected_sessions)
                    .iter()
                    .map(|l| format!("  {l}")),
            );
        }
        let unassigned = s
            .sessions
            .iter()
            .filter(|e| e.place.is_none())
            .cloned()
            .collect::<Vec<_>>();
        if !unassigned.is_empty() {
            lines.push(format!(
                "Unassigned: {}",
                session_counts(&unassigned, false)
            ));
        }
    } else {
        lines.push(format!("Studio: {}", session_counts(&s.sessions, false)));
        lines.extend(play(None, &s.sessions));
    }
    if s.conflicting_owners > 0 {
        lines.push(format!(
            "Conflicting Play servers: {}. Only the first server is recording.",
            s.conflicting_owners
        ));
    }
    lines.join("\n")
}
pub fn schema(project: &str, q: &SchemaQuery, label: &str, s: ProjectSchema) -> String {
    let mut rows = vec![];
    let places = |p: &[String]| {
        if q.place.is_none() && !p.is_empty() {
            format!(", places [{}]", p.join(", "))
        } else {
            String::new()
        }
    };
    let matching = q
        .search
        .as_ref()
        .map_or_else(String::new, |m| format!(" matching \"{}\"", quoted(m)));
    let mut out = format!(
        "{}: {}, {}{matching} ({label})",
        safe(project),
        number(s.endpoints.len(), "remote"),
        number(s.states.len(), "state")
    );
    for e in s.endpoints {
        let mut opts = vec![e.direction.replace('_', " "), e.kind];
        for (on, label) in [
            (e.has_check, "check"),
            (e.await_void, "await"),
            (e.unreliable, "unreliable"),
        ] {
            if on {
                opts.push(label.into());
            }
        }
        let params = e
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, p.ty))
            .collect::<Vec<_>>()
            .join(", ");
        let ret = if e.return_types.len() == 1 {
            e.return_types[0].clone()
        } else {
            format!("({})", e.return_types.join(", "))
        };
        rows.push((
            e.source_file,
            e.line,
            format!(
                "{}:{}({params}) -> {ret}, {}{}",
                e.specifier,
                e.name,
                opts.join(", "),
                places(&e.places)
            ),
        ));
    }
    for st in s.states {
        let key = st
            .dict_key_type
            .map_or_else(String::new, |k| format!("{k} -> "));
        rows.push((
            st.source_file,
            st.line,
            format!(
                "{}:{} {}, {}, {key}{}{}{}",
                st.specifier,
                st.name,
                st.kind,
                st.visibility,
                st.value_type,
                if st.nullable { "?" } else { "" },
                places(&st.places)
            ),
        ));
    }
    if rows.is_empty() {
        return format!(
            "{out}\n{}",
            q.search
                .as_ref()
                .map_or("No declarations.".into(), |s| format!(
                    "No declarations match \"{}\".",
                    quoted(s)
                ))
        );
    }
    rows.sort();
    let mut previous = String::new();
    for (file, line, value) in rows {
        if previous != file {
            write!(out, "\n\n{}", safe(&file)).unwrap();
            previous = file;
        }
        write!(out, "\n  :{line} {}", safe(&value)).unwrap();
    }
    out
}

fn start<T>(r: &LiveResponse<T>) -> String {
    let mut title = safe(&r.project);
    if let Some(place) = &r.place {
        write!(title, "/{}", safe(place)).unwrap();
    }
    let mut body = if let Some(run) = &r.run {
        header(run, r.last_good_revision, r.compile_status == "error").join("\n")
    } else if r.phase == "awaiting" {
        "Play server connected. Waiting for the dev recorder. Sync a dev build and press Play."
            .into()
    } else {
        "Play has not started. Press Play in Studio.".into()
    };
    if r.run.is_none() && r.compile_status == "error" {
        write!(body, "\n{}", failed(r.last_good_revision)).unwrap();
    }
    format!("{title}: {body}")
}
fn change(c: &Change, full: bool) -> String {
    if c.op == "access" {
        return format!(
            "viewers [{}] -> [{}]",
            names(&c.viewers_before),
            names(&c.viewers_after)
        );
    }
    let show = |v: &Option<Value>| v.as_ref().map_or("<absent>".into(), |v| value(v, full, 0));
    format!("{} -> {}", show(&c.before), show(&c.after))
}
fn recipients(t: &Target) -> String {
    if t.count == 0 {
        return " to 0 players".into();
    }
    if t.mode == "fireAll" {
        return format!(
            " to all ({}){}",
            t.count,
            if t.partial { " (partial)" } else { "" }
        );
    }
    let shown = t.players.len().min(MCP_INLINE_ITEMS);
    let mut list = if shown == 0 {
        format!(
            " to {} player{}",
            t.count,
            if t.count == 1 { "" } else { "s" }
        )
    } else {
        format!(" to {}", names(&t.players[..shown]))
    };
    if shown > 0 && t.count > shown as u64 {
        write!(list, ", +{} more", t.count - shown as u64).unwrap();
    }
    if t.partial {
        list.push_str(" (partial)");
    }
    list
}
fn render(e: &Occurrence, name: &str, detail: bool, problem: bool, count: u64) -> String {
    let when = time(e.at_ms);
    let prefix = if problem {
        format!("#{} {}", e.id, e.class)
    } else if detail {
        format!(
            "#{} {when} {}",
            e.id,
            if e.class.is_empty() { "OK" } else { &e.class }
        )
    } else {
        format!(
            "{when} #{} {}",
            e.id,
            if e.class.is_empty() {
                e.category.trim_end_matches('s')
            } else {
                &e.class
            }
        )
    };
    let frequency = if !problem {
        String::new()
    } else if count == 1 {
        format!(" (once, at {when})")
    } else {
        format!(" ({count} times, last at {when})")
    };
    let location = e
        .location
        .as_ref()
        .or(e.declaration.as_ref())
        .map_or_else(String::new, |l| format!("{}: ", loc(l)));
    let mut line = match &e.record {
        Event::Remote(r) => {
            let target = if let Some(p) = &r.actor {
                format!(
                    "{} {}",
                    if problem || detail {
                        ", called by"
                    } else {
                        " from"
                    },
                    safe(&p.name)
                )
            } else if let Some(t) = &r.target {
                recipients(t)
            } else {
                String::new()
            };
            let args = r
                .args
                .iter()
                .map(|a| format!("{} = {}", safe(&a.name), value(&a.value, detail, 0)))
                .collect::<Vec<_>>()
                .join(", ");
            let reason = r
                .reason
                .as_deref()
                .map(|s| safe(if e.location.is_some() { bare(s) } else { s }))
                .unwrap_or_default();
            let reason = if let Some(i) = r.check_index {
                if r.outcome == "blocked" {
                    format!("check #{i} returned false")
                } else {
                    format!("check #{i} threw: {reason}")
                }
            } else {
                reason
            };
            let dur = r
                .handler_us
                .map(|us| format!("{:.1} ms", us as f64 / 1000.0));
            let ret = r.returns.as_ref().map(|values| {
                let v = values
                    .iter()
                    .map(|v| value(v, detail, 0))
                    .collect::<Vec<_>>();
                if v.len() == 1 {
                    v[0].clone()
                } else {
                    format!("({})", v.join(", "))
                }
            });
            let mut text = format!(
                "{prefix} {}{}{target}{frequency}",
                if problem && e.class == "ERROR" {
                    "in "
                } else {
                    ""
                },
                safe(name)
            );
            if detail {
                write!(
                    text,
                    "\n  {}, {}, {}, {}",
                    safe(&r.wire),
                    r.direction.replace('_', " "),
                    r.call,
                    if r.unreliable {
                        "unreliable"
                    } else {
                        "reliable"
                    }
                )
                .unwrap();
                if !args.is_empty() {
                    write!(text, "\n  args: {args}").unwrap();
                }
                write!(
                    text,
                    "\n  validation: {}\n  checks: {}",
                    r.validation, r.checks
                )
                .unwrap();
                if r.actor.is_some() {
                    write!(text, "\n  handler: {}", dur.as_deref().unwrap_or("not run")).unwrap();
                }
                if !reason.is_empty() {
                    write!(text, "\n  error: {location}{reason}").unwrap();
                }
                if let Some(ret) = ret {
                    write!(text, "\n  returns: {ret}").unwrap();
                } else if r.call == "event" {
                    text.push_str("\n  no reply");
                }
                if r.queued == Some(true) {
                    text.push_str("\n  queued");
                }
                if r.count > 1 {
                    write!(text, "\n  Latest sample of {} calls.", r.count).unwrap();
                }
            } else if problem {
                if !reason.is_empty() {
                    write!(text, "\n  {location}{reason}").unwrap();
                }
                if !args.is_empty() {
                    write!(text, "\n  args: {args}").unwrap();
                }
            } else {
                if !args.is_empty() {
                    write!(text, ", {args}").unwrap();
                }
                if let Some(ret) = ret {
                    write!(text, " -> {ret}").unwrap();
                }
                if let Some(dur) = dur {
                    write!(text, ", {dur}").unwrap();
                }
                if r.count > 1 {
                    write!(text, ", latest of {} calls", r.count).unwrap();
                }
                if !reason.is_empty() && r.outcome != "handler_error" {
                    write!(text, ", {reason}").unwrap();
                }
            }
            text
        }
        Event::Log(l) => {
            let side = l
                .player
                .as_ref()
                .map_or("server".into(), |p| format!("{}'s client", safe(&p.name)));
            if problem {
                format!(
                    "{prefix} on {side}{frequency}\n  {location}{}",
                    safe(if e.location.is_some() {
                        bare(&l.message)
                    } else {
                        &l.message
                    })
                )
            } else {
                format!(
                    "{prefix} {side} {}\"{}\"",
                    if detail {
                        format!("{} ", l.level)
                    } else {
                        String::new()
                    },
                    quoted(&l.message)
                )
            }
        }
        Event::State(c) => {
            let mut text = format!(
                "{prefix} {}{} {}",
                safe(name),
                path_text(&c.path),
                change(c, detail)
            );
            if detail {
                write!(text, "\n  viewers: [{}]", names(&c.viewers_after)).unwrap();
            }
            text
        }
    };
    if detail {
        for f in &e.frames {
            if matches!(&e.record, Event::Remote(r) if r.reason.is_some())
                && Some(f) == e.location.as_ref()
            {
                continue;
            }
            write!(line, "\n  at {}", loc(f)).unwrap();
        }
        if let Some(caller) = &e.caller {
            write!(line, "\n  caller: {}", loc(caller)).unwrap();
        }
        if let Some(d) = &e.declaration {
            write!(line, "\n  declared: {}", loc(d)).unwrap();
        }
        if e.partial {
            line.push_str("\n  Some values were shortened during capture.");
        }
        if let Event::Remote(r) = &e.record
            && e.declaration.is_none()
            && r.args
                .iter()
                .enumerate()
                .any(|(i, a)| a.name == format!("arg{}", i + 1))
        {
            line.push_str("\n  Parameter names unavailable for this build.");
        }
    }
    line
}
pub fn activity(r: LiveResponse<ActivityPage>, q: &ActivityQuery) -> String {
    let mut out = start(&r);
    let (Some(run), Some(page)) = (r.run, r.data) else {
        return out;
    };
    let short = |e: &Occurrence| {
        let wire = e.wire().unwrap_or("");
        page.names.get(wire).cloned().unwrap_or_else(|| {
            wire.rsplit('/')
                .next()
                .unwrap_or(wire)
                .replacen(':', ".", 1)
        })
    };
    if let Some(e) = page.detail {
        write!(out, "\n\n{}", render(&e, &short(&e), true, false, 1)).unwrap();
        return out;
    }
    if page.new_run {
        write!(
            out,
            "\nA new Play session started after #{}.",
            q.after_id.unwrap_or(0)
        )
        .unwrap();
    }
    if page.gap {
        if let Some(n) = q.after_id.filter(|n| *n > 0) {
            write!(
                out,
                "\nSome activity after #{n} expired. Showing retained events only."
            )
            .unwrap();
        } else {
            out.push_str("\nEarlier activity expired. Showing retained events only.");
        }
    }
    if page.rows.is_empty() {
        if let Some(id) = q.after_id {
            write!(out, "\nNo matching events after #{id}.").unwrap();
            return out;
        }
        out.push('\n');
        out.push_str(match page.show.as_str() {
            "problems" if q.search.is_some() => "No matching problems.",
            "problems" => empty(&run),
            "state" => "No matching state changes.",
            "logs" => "No matching logs.",
            "remotes" => "No matching remotes.",
            "all" if q.search.is_some() => "No matching activity found.",
            _ => "No activity recorded yet.",
        });
        return out;
    }
    let problems = page.show == "problems";
    if problems {
        write!(
            out,
            "\n{}, newest first",
            number(page.rows.len(), "problem")
        )
        .unwrap();
    } else {
        out.push_str("\nLatest activity, oldest first");
    }
    out.push('\n');
    for row in &page.rows {
        let e = &row.latest;
        let name = short(e);
        if let Some(ms) = row.window_ms {
            let seconds = ms as f64 / 1000.;
            let rate = if ms == 0 {
                String::new()
            } else {
                format!(
                    " ({}/s)",
                    format!("{:.1}", row.count as f64 / seconds).trim_end_matches(".0")
                )
            };
            let (label, unit, latest) = match &e.record {
                Event::Remote(m) => (
                    format!(
                        "remote {}{}",
                        safe(&name),
                        m.actor.as_ref().map_or_else(
                            || m.target.as_ref().map_or_else(String::new, recipients),
                            |p| format!(" from {}", safe(&p.name))
                        )
                    ),
                    "calls",
                    if m.args.is_empty() {
                        String::new()
                    } else {
                        format!(
                            ", latest {}",
                            m.args
                                .iter()
                                .map(|a| format!(
                                    "{} = {}",
                                    safe(&a.name),
                                    value(&a.value, false, 0)
                                ))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                ),
                Event::State(c) => (
                    format!("state {}{}", safe(&name), path_text(&c.path)),
                    "changes",
                    format!(
                        ", now {}",
                        c.after.as_ref().map_or("?".into(), |v| value(v, false, 0))
                    ),
                ),
                _ => continue,
            };
            write!(
                out,
                "\n{} #{} busy {label}, {} {unit} in {seconds}s{rate}{latest}",
                time(e.at_ms),
                e.id,
                row.count
            )
            .unwrap();
        } else {
            write!(out, "\n{}", render(e, &name, false, problems, row.count)).unwrap();
        }
    }
    if page.more {
        if q.after_id.is_some() {
            write!(
                out,
                "\nMore events follow. Use after_id {} with the same filters to continue.",
                page.through_id.unwrap_or(0)
            )
            .unwrap();
        } else {
            write!(
                out,
                "\nShowing the latest {} of {} rows. Narrow by match or place.",
                page.rows.len(),
                page.matched
            )
            .unwrap();
        }
    }
    out
}
fn viewer_text(item: &StateItem) -> String {
    format!(
        "viewers: [{}]{}{}",
        names(&item.viewers),
        if item.viewers_scope == "anyRow" {
            " (any row)"
        } else {
            ""
        },
        if item.viewers_partial {
            " (partial)"
        } else {
            ""
        }
    )
}
fn item_value(item: &StateItem, full: bool) -> String {
    if !item.ready {
        return "Waiting for the first state snapshot.".into();
    }
    if let Some(v) = &item.value {
        return value(v, full, 0);
    }
    if item.key.is_some() || item.store_kind == "global" {
        return if item.partial {
            "<not captured>"
        } else {
            "nil"
        }
        .into();
    }
    format!("<{} rows>", item.row_count)
}
pub fn state(r: LiveResponse<StatePage>, q: &StateQuery) -> String {
    let mut out = start(&r);
    let Some(page) = r.data else { return out };
    if r.phase == "stopped" {
        out.push_str("\nLast recorded state. Values are no longer updating.");
    }
    if let Some(t) = page.before_leave_at_ms {
        write!(out, "\nLast state before players left at {}.", time(t)).unwrap();
    }
    let Some(first) = page.items.first() else {
        if page.more {
            out.push_str(
                "\nThis state row exceeds the Companion HTTP page size. Set path to a field.",
            );
            return out;
        }
        out.push_str(match (page.partial, page.path.is_some()) {
            (true, true) => "\nNot captured. The snapshot is incomplete.",
            (true, false) => "\nWaiting for the first state snapshot.",
            _ => "\nNo state stores registered in this Play session.",
        });
        return out;
    };
    if page.partial {
        out.push_str("\nThe snapshot is incomplete.");
    }
    let access = |item: &StateItem| {
        format!(
            "{}, {}",
            safe(&item.store_kind),
            if item.public { "public" } else { "private" }
        )
    };
    if q.path.is_none() {
        write!(out, "\n{}\n", number(page.matched, "store")).unwrap();
        for item in &page.items {
            let suffix = item.key.as_ref().map_or_else(String::new, Key::suffix);
            let name = item.path.strip_suffix(&suffix).unwrap_or(&item.path);
            write!(out, "\n{} {} ", path_text(name), access(item)).unwrap();
            if !suffix.is_empty() {
                write!(out, "{} = ", path_text(suffix.trim_start_matches('.'))).unwrap();
            }
            out.push_str(&item_value(item, false));
            if !item.public && item.ready {
                write!(out, ", {}", viewer_text(item)).unwrap();
            }
            if item.partial {
                out.push_str(" (partial)");
            }
        }
    } else {
        write!(out, "\n\n{}: {}", path_text(&first.path), access(first)).unwrap();
        if first.viewers_scope == "anyRow" {
            write!(out, " {}", item_value(first, true)).unwrap();
        }
        if first.ready {
            write!(out, "\n{}", viewer_text(first)).unwrap();
        }
        if page.items.len() == 1
            && first.viewers_scope != "anyRow"
            && (!page.more || first.value.is_some())
        {
            write!(out, "\nvalue: {}", item_value(first, true)).unwrap();
        }
        for item in page.items.iter().skip(1) {
            write!(
                out,
                "\n  {} = {}",
                path_text(&item.path),
                item_value(item, true)
            )
            .unwrap();
            if first.viewers_scope == "anyRow" {
                write!(out, ", {}", viewer_text(item)).unwrap();
            }
            if let Some(Key::Team { name, .. }) = &item.key {
                write!(out, ", Team {}", safe(name)).unwrap();
            }
        }
        if let Some(e) = &first.recent
            && let Event::State(c) = &e.record
        {
            write!(
                out,
                "\nrecent: {} at {} (#{})",
                change(c, false),
                time(e.at_ms),
                e.id
            )
            .unwrap();
        }
        if let Some(d) = &first.declaration {
            write!(out, "\ndeclared: {}", loc(d)).unwrap();
        }
        if page.items.iter().any(|i| {
            i.value.as_ref().is_some_and(shortened)
                || (i.partial && i.value.is_none() && i.viewers_scope != "anyRow" && !page.partial)
        }) {
            out.push_str("\nSome values were shortened during capture.");
        }
    }
    if page.more {
        out.push_str("\nMore rows omitted. Set path to a store or row.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SyncTool;
    use serde_json::json;

    fn sam() -> Player {
        Player {
            name: "Sam".into(),
            id: 1,
        }
    }
    fn ada() -> Player {
        Player {
            name: "Ada".into(),
            id: 2,
        }
    }
    fn run(rev: u64) -> RunSummary {
        RunSummary {
            phase: "playing".into(),
            at_ms: 134000,
            players: vec![sam()],
            build_revision: Some(rev),
            freshness: if rev == 14 { "latest" } else { "outdated" }.into(),
            ..Default::default()
        }
    }
    fn live<T>(run: RunSummary, data: T) -> LiveResponse<T> {
        LiveResponse {
            project: "sky-arena".into(),
            project_root: String::new(),
            protocol_version: COMPANION_PROTOCOL_VERSION,
            place: None,
            revision: 14,
            last_good_revision: Some(14),
            compile_status: "ok".into(),
            phase: run.phase.clone(),
            run: Some(run),
            data: Some(data),
        }
    }
    fn session(mode: &str) -> StudioSession {
        serde_json::from_value(
            json!({"instanceId":"test","mode":mode,"placeId":0,"gameId":0,
            "transport":"websocket","connectedAtMs":0,"lastSeenMs":0}),
        )
        .unwrap()
    }
    fn status_fixture() -> StatusResponse {
        StatusResponse {
            project: "sky-arena".into(),
            project_root: String::new(),
            protocol_version: COMPANION_PROTOCOL_VERSION,
            is_multi_place: false,
            project_place_ids: vec![],
            places: vec![],
            last_good_build: None,
            last_good_revision: Some(14),
            live: vec![run(14)],
            conflicting_owners: 0,
            compile: CompileSnapshot {
                revision: 14,
                status: "ok".into(),
                ..Default::default()
            },
            sessions: vec![session("edit"), session("play_server")],
            sync: Some(SyncInfo {
                tool: SyncTool::Rojo,
                port: 34872,
            }),
        }
    }
    #[test]
    fn exact_status_examples() {
        let mut s = status_fixture();
        assert_eq!(
            status(s.clone()),
            r##"sky-arena: build 14 ok, rojo on 34872
Studio: 1 edit, 1 play_server
playing for 2:14, 1 player (Sam), build 14 (latest)
No problems in this Play session."##
        );
        s.compile.status = "error".into();
        s.compile.revision = 15;
        s.compile.error_count = 1;
        s.compile.diagnostics.push(DiagnosticEntry{severity:"error".into(),code:"import/cross-realm".into(),
            message:"\x60client\x60 module cannot import \x60server\x60 module \x60src/server/Shop.luau\x60".into(),
            file:Some("src/client/main.luau".into()),line:Some(1),column:Some(22)});
        assert_eq!(
            status(s),
            r##"sky-arena: build 15 failed, 1 error, 0 warnings, rojo on 34872
src/client/main.luau:1:22 [import/cross-realm] `client` module cannot import `server` module `src/server/Shop.luau`
Studio: 1 edit, 1 play_server
playing for 2:14, 1 player (Sam), build 14
BUILD FAILED: Latest successful build is 14. Fix the build errors before retesting.
No problems in this Play session."##
        );
        let mut s = status_fixture();
        s.is_multi_place = true;
        s.live[0] = run(12);
        s.live[0].place = Some("arena".into());
        s.live[0].problems = Problems {
            errors: 1,
            rejected: 1,
            warnings: 1,
            blocked: 0,
        };
        s.sessions = vec![session("edit")];
        for (name, id, port, mode) in [
            ("arena", 1002, 34874, "play_server"),
            ("lobby", 1001, 34872, "edit"),
        ] {
            s.places.push(PlaceInfo {
                name: name.into(),
                place_ids: vec![id],
                groups: vec!["hud".into()],
                sync: Some(SyncInfo {
                    tool: SyncTool::Rojo,
                    port,
                }),
                connected_sessions: vec![session(mode)],
            });
        }
        assert_eq!(
            status(s),
            r##"sky-arena: build 14 ok, 2 places
arena: groups [hud], IDs [1002], rojo on 34874, 0 edit, 1 play_server
  playing for 2:14, 1 player (Sam), build 12
  OUT OF DATE: Play uses build 12. Latest build is 14. Stop and press Play to test it.
  1 error, 1 rejected, 1 warning. See rogrid_activity.
lobby: groups [hud], IDs [1001], rojo on 34872, 1 edit, 0 play_server
  Play has not started.
Unassigned: 1 edit"##
        );
    }
    #[test]
    fn exact_schema_example() {
        let endpoint = |name: &str, line: u32, has_check: bool, params: Value| {
            serde_json::from_value(json!({
            "specifier":"@net/server/Shop","name":name,"sourceFile":"src/server/Shop.luau","line":line,"scope":"root","places":[],
            "params":params,"direction":"client_to_server","kind":"request","unreliable":false,"awaitVoid":false,"hasCheck":has_check,"returnTypes":["boolean"]
        })).unwrap()
        };
        let store = |name: &str, line: u32, ty: &str| {
            serde_json::from_value(json!({
            "specifier":"@state/server/Shop","name":name,"sourceFile":"src/server/Shop.luau","line":line,"scope":"root","places":[],
            "kind":"player","visibility":"private","valueType":ty,"nullable":false
        })).unwrap()
        };
        let item = json!({"name":"itemId","ty":"string"});
        let project = ProjectSchema {
            endpoints: vec![
                endpoint("sell", 24, false, json!([item])),
                endpoint(
                    "buy",
                    15,
                    true,
                    json!([item,{"name":"amount","ty":"number"}]),
                ),
            ],
            states: vec![
                store("inventory", 5, "{ equipped: string, items: { string } }"),
                store("coins", 4, "number"),
            ],
        };
        let q = SchemaQuery::parse(json!({"match":"Shop"})).unwrap();
        assert_eq!(
            schema("sky-arena", &q, "build 14", project),
            r##"sky-arena: 2 remotes, 2 states matching "Shop" (build 14)

src/server/Shop.luau
  :4 @state/server/Shop:coins player, private, number
  :5 @state/server/Shop:inventory player, private, { equipped: string, items: { string } }
  :15 @net/server/Shop:buy(itemId: string, amount: number) -> boolean, client to server, request, check
  :24 @net/server/Shop:sell(itemId: string) -> boolean, client to server, request"##
        );
    }
    fn event(id: u64, seconds: u64, class: &str, record: Value) -> Occurrence {
        let category = match record["kind"].as_str().unwrap() {
            "remote" => "remotes",
            "log" => "logs",
            _ => "state",
        };
        serde_json::from_value(json!({"id":id,"atMs":seconds*1000,"category":category,"class":class,"record":record,"partial":false,"frames":[]})).unwrap()
    }
    fn row(latest: Occurrence, count: u64) -> ActivityRow {
        ActivityRow {
            kind: "occurrence".into(),
            latest: latest.into(),
            count,
            first_at_ms: 0,
            window_ms: None,
        }
    }
    fn call(name: &str, outcome: &str, args: Value) -> Value {
        json!({"kind":"remote","wire":format!("@net/server/{name}"),"direction":"client_to_server","call":"request",
            "actor":sam(),"unreliable":false,"validation":"passed","checks":"passed","args":args,"outcome":outcome,"count":1})
    }
    fn purchase(item: &str) -> Value {
        json!([{"name":"itemId","value":item},{"name":"amount","value":1}])
    }
    fn location(file: &str, line: usize) -> Location {
        Location {
            file: format!("src/server/{file}.luau"),
            line,
        }
    }
    fn failure() -> Occurrence {
        let mut buy = call("Shop:buy", "handler_error", purchase("IronSword"));
        buy["reason"] =
            json!("ServerScriptService.RoGrid.Shop:18: attempt to index nil with 'price'");
        buy["handlerUs"] = json!(200);
        let mut e = event(1484, 132, "ERROR", buy);
        e.location = Some(location("Shop", 18));
        e.frames = vec![location("Shop", 18)];
        e.declaration = Some(location("Shop", 15));
        e
    }
    #[test]
    fn exact_problems_and_stale_detail_examples() {
        let mut vote = call(
            "Match:vote",
            "rejected",
            json!([{"name":"map","value":{"kind":"nil"}}]),
        );
        vote["reason"] = json!("map expected string, got nil");
        let mut vote = event(1455, 93, "REJECTED", vote);
        vote.declaration = Some(location("Match", 31));
        let warning = event(
            1201,
            24,
            "WARNING",
            json!({"kind":"log","side":"client","player":sam(),"level":"warning",
            "message":"Infinite yield possible on 'Players.Sam.PlayerGui:WaitForChild(\"ShopGui\")'"}),
        );
        let page = ActivityPage {
            show: "problems".into(),
            rows: vec![row(failure(), 3), row(vote, 12), row(warning, 1)],
            ..Default::default()
        };
        assert_eq!(
            activity(live(run(14), page), &ActivityQuery::default()),
            r##"sky-arena: playing for 2:14, 1 player (Sam), build 14 (latest)
3 problems, newest first

#1484 ERROR in Shop.buy, called by Sam (3 times, last at 2:12)
  src/server/Shop.luau:18: attempt to index nil with 'price'
  args: itemId = "IronSword", amount = 1
#1455 REJECTED Match.vote, called by Sam (12 times, last at 1:33)
  src/server/Match.luau:31: map expected string, got nil
  args: map = nil
#1201 WARNING on Sam's client (once, at 0:24)
  Infinite yield possible on 'Players.Sam.PlayerGui:WaitForChild("ShopGui")'"##
        );
        let page = ActivityPage {
            detail: Some(failure().into()),
            ..Default::default()
        };
        assert_eq!(
            activity(
                live(run(12), page),
                &ActivityQuery::parse(json!({"event_id":1484})).unwrap()
            ),
            r##"sky-arena: playing for 2:14, 1 player (Sam), build 12
OUT OF DATE: Play uses build 12. Latest build is 14. Stop and press Play to test it.

#1484 2:12 ERROR Shop.buy, called by Sam
  @net/server/Shop:buy, client to server, request, reliable
  args: itemId = "IronSword", amount = 1
  validation: passed
  checks: passed
  handler: 0.2 ms
  error: src/server/Shop.luau:18: attempt to index nil with 'price'
  declared: src/server/Shop.luau:15"##
        );
    }
    fn edit(wire: &str, path: &str, before: Value, after: Value) -> Value {
        json!({"kind":"state","wire":format!("@state/server/{wire}"),"key":{"kind":"global"},"op":"edit","path":path,"before":before,"after":after,"viewersBefore":[],"viewersAfter":[]})
    }
    #[test]
    fn exact_timeline_example() {
        let toast = json!({"kind":"remote","wire":"@net/client/Hud:toast","direction":"server_to_client","call":"event","outcome":"ok","count":1,
            "unreliable":false,"validation":"skipped","checks":"none","args":[{"name":"msg","value":"Fight!"}],"target":{"mode":"fireAll","players":[sam()],"count":1,"partial":false}});
        let mut buy = call("Shop:buy", "ok", purchase("Potion"));
        buy["handlerUs"] = json!(300);
        buy["returns"] = json!([true]);
        let mut blocked = call("Shop:buy", "blocked", purchase("Cape"));
        blocked["checkIndex"] = json!(1);
        let aim = call(
            "Match:aim",
            "ok",
            json!([{"name":"position","value":{"kind":"roblox","type":"Vector3","text":"12, 4, -34"}}]),
        );
        let mut error = failure();
        error.id = 1442;
        let mut rows = vec![
            row(
                event(
                    1268,
                    122,
                    "",
                    edit("Match:round", ".phase", json!("waiting"), json!("fighting")),
                ),
                1,
            ),
            row(event(1269, 122, "", toast), 1),
            row(event(1375, 129, "", buy), 1),
            row(
                event(
                    1376,
                    129,
                    "",
                    edit("Shop:coins", ".Sam", json!(250), json!(240)),
                ),
                1,
            ),
            row(
                event(
                    1398,
                    130,
                    "",
                    json!({"kind":"log","side":"server","level":"output","message":"Saved profile for Sam"}),
                ),
                1,
            ),
            row(event(1420, 131, "BLOCKED", blocked), 1),
            row(error, 1),
            row(event(1483, 133, "", aim), 580),
            row(
                event(
                    1486,
                    134,
                    "",
                    edit("Match:round", ".timeLeft", json!(49), json!(48)),
                ),
                10,
            ),
        ];
        for r in &mut rows[7..] {
            r.kind = "busy".into();
            r.window_ms = Some(10000);
        }
        let page = ActivityPage {
            show: "all".into(),
            rows,
            ..Default::default()
        };
        assert_eq!(
            activity(
                live(run(14), page),
                &ActivityQuery::parse(json!({"show":"all"})).unwrap()
            ),
            r##"sky-arena: playing for 2:14, 1 player (Sam), build 14 (latest)
Latest activity, oldest first

2:02 #1268 state Match.round.phase "waiting" -> "fighting"
2:02 #1269 remote Hud.toast to all (1), msg = "Fight!"
2:09 #1375 remote Shop.buy from Sam, itemId = "Potion", amount = 1 -> true, 0.3 ms
2:09 #1376 state Shop.coins.Sam 250 -> 240
2:10 #1398 log server "Saved profile for Sam"
2:11 #1420 BLOCKED Shop.buy from Sam, itemId = "Cape", amount = 1, check #1 returned false
2:12 #1442 ERROR Shop.buy from Sam, itemId = "IronSword", amount = 1, 0.2 ms
2:13 #1483 busy remote Match.aim from Sam, 580 calls in 10s (58/s), latest position = Vector3(12, 4, -34)
2:14 #1486 busy state Match.round.timeLeft, 10 changes in 10s (1/s), now 48"##
        );
    }
    fn item(path: &str, kind: &str, public: bool, value: Option<Value>) -> StateItem {
        StateItem {
            path: path.into(),
            store_kind: kind.into(),
            public,
            wire: String::new(),
            ready: true,
            row_count: 1,
            key: None,
            value,
            viewers: if public { vec![] } else { vec![sam()] },
            viewers_partial: false,
            viewers_scope: "row".into(),
            recent: None,
            declaration: None,
            partial: false,
        }
    }
    fn table(entries: Vec<(&str, Value)>) -> Value {
        json!({"kind":"table","partial":false,"count":entries.len(),"entries":entries.into_iter().map(|(key,value)|json!({"key":key,"value":value})).collect::<Vec<_>>()})
    }
    #[test]
    fn exact_state_examples() {
        let mut enemies = item("Match.enemies", "dict", true, None);
        enemies.row_count = 24;
        let round = item(
            "Match.round",
            "global",
            true,
            Some(table(vec![
                ("map", json!("Canyon")),
                ("phase", json!("fighting")),
                ("timeLeft", json!(48)),
            ])),
        );
        let mut coins = item("Shop.coins.Sam", "player", false, Some(json!(240)));
        coins.key = Some(Key::Player { player: sam() });
        let mut inventory = item(
            "Shop.inventory.Sam",
            "player",
            false,
            Some(table(vec![
                ("equipped", json!("")),
                ("items", table(vec![("a", json!(1)), ("b", json!(2))])),
            ])),
        );
        inventory.key = coins.key.clone();
        let page = StatePage {
            items: vec![enemies, round, coins.clone(), inventory],
            matched: 4,
            ..Default::default()
        };
        assert_eq!(
            state(live(run(14), page), &StateQuery::default()),
            r##"sky-arena: playing for 2:14, 1 player (Sam), build 14 (latest)
4 stores

Match.enemies dict, public <24 rows>
Match.round global, public { map: "Canyon", phase: "fighting", timeLeft: 48 }
Shop.coins player, private Sam = 240, viewers: [Sam]
Shop.inventory player, private Sam = { equipped: "", items: <2 items> }, viewers: [Sam]"##
        );
        coins.recent = Some(event(
            1481,
            129,
            "",
            edit("Shop:coins", ".Sam", json!(250), json!(240)),
        ));
        coins.declaration = Some(location("Shop", 4));
        let q = StateQuery::parse(json!({"path":"Shop.coins.Sam"})).unwrap();
        let page = StatePage {
            items: vec![coins],
            path: q.path.clone(),
            ..Default::default()
        };
        assert_eq!(
            state(live(run(12), page), &q),
            r##"sky-arena: playing for 2:14, 1 player (Sam), build 12
OUT OF DATE: Play uses build 12. Latest build is 14. Stop and press Play to test it.

Shop.coins.Sam: player, private
viewers: [Sam]
value: 240
recent: 250 -> 240 at 2:09 (#1481)
declared: src/server/Shop.luau:4"##
        );
        let mut plots = item("Game.plots", "dict", false, None);
        plots.row_count = 2;
        plots.viewers_scope = "anyRow".into();
        plots.viewers = vec![ada(), sam()];
        plots.declaration = Some(location("Game", 12));
        let mut a = item(
            "Game.plots.A",
            "dict",
            false,
            Some(table(vec![("level", json!(2)), ("locked", json!(false))])),
        );
        a.viewers = plots.viewers.clone();
        let mut b = item(
            "Game.plots.B",
            "dict",
            false,
            Some(table(vec![("level", json!(1)), ("locked", json!(true))])),
        );
        b.viewers.clear();
        let mut current = run(14);
        current.players = plots.viewers.clone();
        let q = StateQuery::parse(json!({"path":"Game.plots"})).unwrap();
        let page = StatePage {
            items: vec![plots, a, b],
            path: q.path.clone(),
            ..Default::default()
        };
        assert_eq!(
            state(live(current, page), &q),
            r##"sky-arena: playing for 2:14, 2 players (Ada, Sam), build 14 (latest)

Game.plots: dict, private <2 rows>
viewers: [Ada, Sam] (any row)
  Game.plots.A = { level: 2, locked: false }, viewers: [Ada, Sam]
  Game.plots.B = { level: 1, locked: true }, viewers: []
declared: src/server/Game.luau:12"##
        );
    }
    #[test]
    fn exact_lifecycle_examples() {
        assert_eq!(
            offline(crate::config::parse_str("[project]\nname='sky-arena'\n").unwrap()),
            r##"sky-arena: rogrid dev is offline. Start rogrid dev in this project to read Play data."##
        );
        let mut s = status_fixture();
        s.sync = None;
        s.live.clear();
        s.sessions.pop();
        assert_eq!(
            status(s),
            r##"sky-arena: build 14 ok, sync off
Studio: 1 edit
Play has not started. Press Play in Studio."##
        );
        let mut awaiting = live(run(14), ActivityPage::default());
        awaiting.run = None;
        awaiting.phase = "awaiting".into();
        assert_eq!(
            start(&awaiting),
            r##"sky-arena: Play server connected. Waiting for the dev recorder. Sync a dev build and press Play."##
        );
        let mut short = run(14);
        short.at_ms = 3000;
        for (show, expected) in [
            (
                "problems",
                r##"sky-arena: playing for 0:03, 1 player (Sam), build 14 (latest)
No problems in this Play session."##,
            ),
            (
                "all",
                r##"sky-arena: playing for 0:03, 1 player (Sam), build 14 (latest)
No activity recorded yet."##,
            ),
        ] {
            let page = ActivityPage {
                show: show.into(),
                ..Default::default()
            };
            assert_eq!(
                activity(live(short.clone(), page), &ActivityQuery::default()),
                expected
            );
        }
        assert_eq!(
            state(live(short, StatePage::default()), &StateQuery::default()),
            r##"sky-arena: playing for 0:03, 1 player (Sam), build 14 (latest)
No state stores registered in this Play session."##
        );
        let mut stopped = run(14);
        stopped.phase = "stopped".into();
        assert_eq!(
            activity(
                live(stopped.clone(), ActivityPage::default()),
                &ActivityQuery::parse(json!({"after_id":1486})).unwrap()
            ),
            r##"sky-arena: stopped at 2:14, last Play session, build 14 (latest)
No matching events after #1486."##
        );
        let saved = state(live(stopped, StatePage::default()), &StateQuery::default());
        assert_eq!(
            saved.lines().take(2).collect::<Vec<_>>().join("\n"),
            r##"sky-arena: stopped at 2:14, last Play session, build 14 (latest)
Last recorded state. Values are no longer updating."##
        );
        let places = ["arena".to_owned(), "lobby".to_owned()];
        assert_eq!(
            validate_declared_place(Some("test"), places.iter()).unwrap_err(),
            r##"Unknown place "test". Declared places are arena and lobby."##
        );
    }

    #[test]
    fn exact_filtered_empty_and_disconnected_status() {
        let q = ActivityQuery::parse(json!({"show":"all","match":"missing"})).unwrap();
        let data = ActivityPage {
            show: "all".into(),
            ..Default::default()
        };
        assert_eq!(
            activity(live(run(14), data), &q),
            "sky-arena: playing for 2:14, 1 player (Sam), build 14 (latest)\nNo matching activity found."
        );
        let mut s = status_fixture();
        s.live[0].phase = "stopped".into();
        s.live[0].awaiting_recorder = true;
        assert_eq!(
            status(s),
            "sky-arena: build 14 ok, rojo on 34872\nStudio: 1 edit, 1 play_server\nPlay server connected. Waiting for the dev recorder. Sync a dev build and press Play.\nstopped at 2:14, last Play session, build 14 (latest)\nNo problems in this Play session."
        );
        let mut disconnected = run(14);
        disconnected.phase = "disconnected".into();
        assert_eq!(
            header(&disconnected, Some(14), false),
            [
                "Play disconnected at 2:14. Showing the last received data. The end may be incomplete. Build 14 (latest)"
            ]
        );
    }

    #[test]
    fn exact_sample_details_and_recipient_lists() {
        let mut m = call(
            "Shop:buy",
            "ok",
            json!([{"name":"arg1","value":{"kind":"cut","reason":"cycle"}}]),
        );
        m["count"] = json!(7);
        let mut e = event(1, 2, "", m);
        e.partial = true;
        assert_eq!(
            render(&e, "Shop.buy", true, false, 7),
            "#1 0:02 OK Shop.buy, called by Sam\n  @net/server/Shop:buy, client to server, request, reliable\n  args: arg1 = <cycle>\n  validation: passed\n  checks: passed\n  handler: not run\n  Latest sample of 7 calls.\n  Some values were shortened during capture.\n  Parameter names unavailable for this build."
        );
        assert_eq!(
            render(&e, "Shop.buy", false, false, 7),
            "0:02 #1 remote Shop.buy from Sam, arg1 = <cycle>, latest of 7 calls"
        );
        let mut target = Target {
            mode: "fireAll".into(),
            count: 0,
            players: vec![],
            partial: false,
        };
        assert_eq!(recipients(&target), " to 0 players");
        target.mode = "fire".into();
        target.count = 64;
        target.players = ["Ada", "Ben", "Cam", "Dan", "Eve"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Player {
                id: i as i64,
                name: name.into(),
            })
            .collect();
        target.partial = true;
        assert_eq!(
            recipients(&target),
            " to Ada, Ben, Cam, Dan, +60 more (partial)"
        );
        let mut busy = row(event(2, 10, "", call("Shop:ping", "ok", json!([]))), 10);
        busy.window_ms = Some(10_000);
        let page = ActivityPage {
            show: "all".into(),
            rows: vec![busy],
            ..Default::default()
        };
        assert_eq!(
            activity(live(run(14), page), &ActivityQuery::default()),
            "sky-arena: playing for 2:14, 1 player (Sam), build 14 (latest)\nLatest activity, oldest first\n\n0:10 #2 busy remote Shop.ping from Sam, 10 calls in 10s (1/s)"
        );
    }

    #[test]
    fn quoted_values_and_literal_keys_are_escaped_once_and_never_clipped() {
        assert_eq!(value(&table(vec![]), true, 0), "{}");
        assert_eq!(
            value(&table(vec![("a.b", json!("hello"))]), true, 0),
            r#"{ ["a.b"]: "hello" }"#
        );
        let text = "é".repeat(9000);
        assert_eq!(value(&json!(text), false, 0), format!("\"{text}\""));
        let d = DiagnosticEntry {
            severity: "error".into(),
            code: "syntax".into(),
            message: "Use \"ok\"\nnext".into(),
            file: None,
            line: None,
            column: None,
        };
        assert_eq!(format_diagnostic_line(&d), "[syntax] Use \"ok\"\\nnext");
    }
}
