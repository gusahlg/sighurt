//! WebKit's web processes, as the kernel lists them: finding the ones this `sig` started, so
//! that the runtime can end those left when its last page has closed.
//!
//! While a view goes from site to site, WebKit keeps web processes of the pages it left (for
//! going back to them) and names them to nobody. When the browser goes, such a process ends
//! the slow way: once it is back in its loop it takes its page apart, its JavaScript heap and
//! its EGL display, and only then exits (`AuxiliaryProcess::didClose` stops the run loop on
//! WPE "to ensure a normal exit"). One of bbc.com lived 43 s after `sig` had exited (louise-pc,
//! 6 December 2026). Nothing of the session is in a web process, so when the last page closes
//! (at shutdown too) the runtime ends them at once, as shutdown ends each view's own.
//!
//! It owns reading `/proc` and the signal. It does not own which processes are WebKit's to
//! keep: the network process, which writes the session's cookies and ends by itself, is never
//! touched, and neither is anything that is not below this process.

use std::fs;

/// A process: its id, its parent's and its name (`comm`, at most 15 bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Process {
    pid: u32,
    parent: u32,
    name: String,
}

/// The name of WebKit's web process, as the kernel cuts it.
const WEB_PROCESS: &str = "WPEWebProcess";

/// Ends every web process below this one, with the sandbox launchers (`bwrap`) it runs under.
/// Returns how many processes were signalled.
pub fn end_web_processes() -> usize {
    let doomed = web_process_trees(std::process::id(), &table());
    for &pid in &doomed {
        // SAFETY: kill(2) on a process found below this one a moment ago. One that is gone
        // already answers ESRCH, which is as good.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
    doomed.len()
}

/// Every process the kernel lists that can be read.
fn table() -> Vec<Process> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            parse_stat(pid, &stat)
        })
        .collect()
}

/// `pid`'s line of `/proc/<pid>/stat`: "pid (name) state parent ...". The name may hold
/// spaces and brackets itself, so it is what stands between the first "(" and the last ")".
fn parse_stat(pid: u32, stat: &str) -> Option<Process> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat.get(open + 1..close)?.to_owned();
    let parent = stat
        .get(close + 1..)?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some(Process { pid, parent, name })
}

/// The name of the sandbox launcher WebKit runs its processes under.
const LAUNCHER: &str = "bwrap";

/// The processes to end: each child of `root` that is a web process, or a sandbox launcher
/// with a web process right below it or below its inner half, and everything below that
/// child. A launcher of the network process is left, and so is any other child whatever runs
/// below it (a shell of the terminal page in which the user started another `sig`).
fn web_process_trees(root: u32, table: &[Process]) -> Vec<u32> {
    let children = |pid: u32| table.iter().filter(move |p| p.parent == pid);
    fn is_web(p: &Process, depth: u32, table: &[Process]) -> bool {
        p.name == WEB_PROCESS
            || (p.name == LAUNCHER
                && depth < 2
                && table
                    .iter()
                    .filter(|c| c.parent == p.pid)
                    .any(|c| is_web(c, depth + 1, table)))
    }
    let mut doomed = Vec::new();
    for child in children(root).filter(|p| is_web(p, 0, table)) {
        let mut tree = vec![child.pid];
        let mut at = 0;
        while at < tree.len() && tree.len() < 64 {
            let below: Vec<u32> = children(tree[at])
                .map(|p| p.pid)
                .filter(|pid| !tree.contains(pid))
                .collect();
            tree.extend(below);
            at += 1;
        }
        doomed.extend(tree);
    }
    doomed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process {
            pid,
            parent,
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_stat_line_gives_the_parent_and_the_name_whatever_the_name_holds() {
        assert_eq!(
            parse_stat(77, "77 (WPEWebProcess) S 60 60 60 0 -1 4194560 ..."),
            Some(process(77, 60, "WPEWebProcess"))
        );
        assert_eq!(
            parse_stat(9, "9 (a) b (c)) R 1 9 9 0"),
            Some(process(9, 1, "a) b (c)"))
        );
        assert_eq!(parse_stat(9, "9 nothing"), None);
        assert_eq!(parse_stat(9, "9 (x) S"), None);
    }

    #[test]
    fn web_processes_and_their_launchers_go_and_nothing_else() {
        let table = [
            process(1, 0, "init"),
            process(10, 1, "sig"),
            // A web process in its sandbox: the launcher, its inner half, the process.
            process(20, 10, "bwrap"),
            process(21, 20, "bwrap"),
            process(22, 21, "WPEWebProcess"),
            // The network process in its sandbox stays.
            process(30, 10, "bwrap"),
            process(31, 30, "bwrap"),
            process(32, 31, "WPENetworkProce"),
            // A web process with no sandbox.
            process(40, 10, "WPEWebProcess"),
            // The terminal page's shell and what it runs stay, another sig with a page too.
            process(50, 10, "fish"),
            process(51, 50, "bwrap"),
            process(52, 50, "sig"),
            process(53, 52, "WPEWebProcess"),
            // Another sig's web process is not below this one.
            process(60, 1, "sig"),
            process(61, 60, "WPEWebProcess"),
        ];
        let mut doomed = web_process_trees(10, &table);
        doomed.sort_unstable();
        assert_eq!(doomed, [20, 21, 22, 40]);
        assert!(web_process_trees(50, &table).is_empty());
    }

    #[test]
    fn this_test_process_has_no_web_process_below_it() {
        assert!(table().iter().any(|p| p.pid == std::process::id()));
        assert_eq!(end_web_processes(), 0);
    }
}
