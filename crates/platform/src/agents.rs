//! The threads of T3 Code and T4 Code, from the database each keeps on this computer. Nothing is written there.
use crate::sqlite::Db;
use smooth_core::agents::{Host, Row};
use std::ffi::CStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The folder of a program.
pub fn root(host: Host) -> Option<PathBuf> {
    let dir = |v: &str| std::env::var_os(v).map(PathBuf::from);
    place(host, dir("T3CODE_HOME"), dir("USERPROFILE"))
}
/// `set`: the folder somebody chose. Both programs go by the same name for it, so it counts as that of T3 Code
/// unless it is the usual one of T4 Code.
fn place(host: Host, set: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let usual = |h: Host| home.as_ref().map(|d| d.join(h.folder()));
    match host {
        Host::T3 => set.or_else(|| usual(host)).filter(|d| usual(Host::T4).as_ref() != Some(d)),
        Host::T4 => usual(host),
    }
}
fn database(root: &Path) -> PathBuf {
    root.join(r"userdata\statev2.sqlite")
}

/// Changes whenever something was written, and costs next to nothing to ask for. `None` when the program has
/// not been used on this computer.
pub fn stamp(root: &Path) -> Option<(u64, SystemTime)> {
    let db = database(root);
    // New entries go to a second file first, which is not there while the program is closed. The time
    // in the folder lags behind, only an open file tells the real one.
    let m = File::open(db.with_extension("sqlite-wal")).or_else(|_| File::open(&db)).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Only what has moved in the last days, and of a conversation nothing but its title.
const THREADS: &CStr = c"
SELECT t.thread_id, t.title,
  (SELECT p.title FROM projection_projects p WHERE p.project_id = t.project_id),
  CASE json_extract(t.payload_json, '$.lineage.relationshipToParent')
    WHEN 'subagent' THEN json_extract(t.payload_json, '$.lineage.parentThreadId') END,
  r.run_id, r.status,
  EXISTS (SELECT 1 FROM orchestration_v2_projection_runs q WHERE q.thread_id = t.thread_id AND q.status = 'queued'),
  (SELECT q.kind FROM orchestration_v2_projection_runtime_requests q
    WHERE q.thread_id = t.thread_id AND q.status = 'pending' ORDER BY q.created_at DESC LIMIT 1),
  (SELECT json_extract(p.payload_json, '$.pendingBackgroundTasks') FROM orchestration_v2_projection_provider_threads p
    WHERE p.provider_thread_id = t.active_provider_thread_id)
FROM orchestration_v2_projection_threads t
LEFT JOIN orchestration_v2_projection_runs r ON r.run_id = (
  SELECT l.run_id FROM orchestration_v2_projection_runs l
  WHERE l.thread_id = t.thread_id AND l.status <> 'queued' ORDER BY l.ordinal DESC LIMIT 1)
WHERE t.updated_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ?1 || ' days')
  AND t.archived_at IS NULL AND t.deleted_at IS NULL";

/// `None` when there is no such database, or one of a version this does not understand.
pub fn read(root: &Path) -> Option<Vec<Row>> {
    let rows = Db::open(&database(root))?.rows(THREADS, 2)?;
    let row = |v: Vec<String>| {
        let [id, title, project, parent, run, status, queued, request, background] = <[String; 9]>::try_from(v).ok()?;
        Some(Row { id, title, project, parent, run, status, queued: queued == "1", request, background })
    };
    rows.into_iter().map(row).collect()
}

/// The address that shows a thread in its program.
pub fn link(host: Host, root: &Path, thread: &str) -> Option<String> {
    let env = std::fs::read_to_string(root.join(r"userdata\environment-id")).ok()?;
    let e = smooth_core::search::encode;
    Some(format!("{}://threads/{}/{}", host.scheme(), e(env.trim()), e(thread)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_program_has_its_folder() {
        let at = |h, set: Option<&str>| place(h, set.map(PathBuf::from), Some(r"C:\u".into()));
        assert_eq!((at(Host::T3, None), at(Host::T4, None)), (Some(r"C:\u\.t3".into()), Some(r"C:\u\.t4".into())));
        assert_eq!((at(Host::T3, Some(r"D:\x")), at(Host::T4, Some(r"D:\x"))), (Some(r"D:\x".into()), Some(r"C:\u\.t4".into())));
        assert_eq!(at(Host::T3, Some(r"C:\u\.t4")), None, "nothing is read twice");
    }
    #[test]
    fn a_link_opens_the_program_of_the_thread() {
        let root = std::env::temp_dir().join(format!("smooth-agents-{}", std::process::id()));
        std::fs::create_dir_all(root.join("userdata")).unwrap();
        std::fs::write(root.join(r"userdata\environment-id"), "env\n").unwrap();
        let links = Host::ALL.map(|h| link(h, &root, "a b"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(links, [Some("t3code://threads/env/a%20b".into()), Some("t4code://threads/env/a%20b".into())]);
    }
}
