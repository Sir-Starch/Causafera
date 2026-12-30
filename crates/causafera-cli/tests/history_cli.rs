//! The experimental V10 history commands, driven through the real binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-cli-v10-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("temporary directory");
        Self(path)
    }

    fn join(&self, name: &str) -> String {
        path_arg(&self.0.join(name)).to_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn path_arg(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

fn causafera(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_causafera"))
        .args(arguments)
        .output()
        .expect("the causafera binary runs")
}

fn succeeded(arguments: &[&str]) -> String {
    let output = causafera(arguments);
    assert!(
        output.status.success(),
        "{arguments:?}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn failed(arguments: &[&str]) -> String {
    let output = causafera(arguments);
    assert!(!output.status.success(), "{arguments:?} succeeded");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Every value of `key=` in `output`, in order.
fn fields<'a>(output: &'a str, key: &str) -> Vec<&'a str> {
    let prefix = format!("{key}=");
    output
        .lines()
        .flat_map(str::split_whitespace)
        .filter_map(|token| token.strip_prefix(prefix.as_str()))
        .collect()
}

fn field<'a>(output: &'a str, key: &str) -> &'a str {
    fields(output, key)
        .first()
        .copied()
        .unwrap_or_else(|| panic!("no `{key}=` in:\n{output}"))
}

fn create(path: &str, ticks: &str, durability: &str) -> String {
    succeeded(&[
        "create",
        "--history-format",
        "v10",
        "--path",
        path,
        "--seed",
        "3",
        "--ticks",
        ticks,
        "--checkpoint-interval",
        "4",
        "--durability",
        durability,
    ])
}

#[test]
fn create_open_and_resume_continue_one_history() {
    let temp = TempDir::new("lifecycle");
    let split = temp.join("split");
    let whole = temp.join("whole");

    let created = create(&split, "6", "group");
    assert_eq!(field(&created, "tick"), "6");
    let opened = succeeded(&["open", "--path", &split]);
    assert_eq!(field(&opened, "tick"), "6");
    // Creating saved the head, so nothing had to be replayed.
    assert_eq!(field(&opened, "replayed_ticks"), "0");
    assert_eq!(
        field(&opened, "continuation"),
        field(&created, "continuation")
    );
    assert_eq!(field(&opened, "physical"), field(&created, "physical"));

    let resumed = succeeded(&["resume", "--path", &split, "--ticks", "3"]);
    assert_eq!(field(&resumed, "tick"), "9");
    let uninterrupted = create(&whole, "9", "every-tick");
    assert_eq!(
        field(&resumed, "continuation"),
        field(&uninterrupted, "continuation")
    );
    assert_eq!(
        field(&resumed, "physical"),
        field(&uninterrupted, "physical")
    );
    assert_ne!(field(&resumed, "physical"), field(&created, "physical"));

    let verified = succeeded(&["archive", "verify", "--full", "--path", &split]);
    assert_eq!(field(&verified, "archive_status"), "verified");
    // Genesis and nine ticks.
    assert_eq!(field(&verified, "commits"), "10");
}

#[test]
fn history_is_queried_by_event_address() {
    let temp = TempDir::new("queries");
    let path = temp.join("history");
    create(&path, "6", "group");

    let listed = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "3", "--limit", "100000",
    ]);
    let events = fields(&listed, "event");
    assert!(!events.is_empty());
    assert_eq!(field(&listed, "events"), events.len().to_string());

    // An event that has a cause, so that both directions are exercised.
    let child = listed
        .lines()
        .find(|line| line.starts_with("event=") && !line.contains(" causes=0 "))
        .map(|line| field(line, "event"))
        .expect("some event has a cause");
    let found = succeeded(&["history", "event", "--path", &path, "--event", child]);
    assert_eq!(field(&found, "status"), "found");
    // Genesis causes come first and have no events to search from.
    let cause = fields(&found, "cause")
        .into_iter()
        .find(|cause| !cause.starts_with("0."))
        .expect("a cause made by an earlier tick");

    let parents = succeeded(&["history", "parents", "--path", &path, "--event", child]);
    assert_eq!(field(&parents, "unresolved"), "0");

    // The whole chain behind the event, not only its own causes.
    let ancestry = succeeded(&[
        "history", "ancestry", "--path", &path, "--event", child, "--limit", "100000",
    ]);
    assert_eq!(field(&ancestry, "complete"), "true");
    assert!(fields(&ancestry, "event").contains(&child), "{ancestry}");
    assert!(fields(&ancestry, "event").contains(&cause), "{ancestry}");

    let children = succeeded(&["history", "children", "--path", &path, "--event", cause]);
    assert!(fields(&children, "event").contains(&child), "{children}");
    assert_eq!(field(&children, "complete"), "true");
    assert_eq!(field(&children, "searched_through"), "6");

    // A budget that stops early says how far it looked.
    let partial = succeeded(&[
        "history",
        "children",
        "--path",
        &path,
        "--event",
        cause,
        "--max-ticks",
        "1",
    ]);
    assert_eq!(field(&partial, "complete"), "false");
    let searched: u64 = field(&partial, "searched_through").parse().unwrap();
    assert!(searched < 6);
}

#[test]
fn the_evidence_of_a_tick_names_events_the_tick_lists() {
    let temp = TempDir::new("evidence");
    let path = temp.join("history");
    create(&path, "6", "group");
    let listed = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "3", "--limit", "100000",
    ]);
    let events = fields(&listed, "event");

    let shown = succeeded(&[
        "history", "evidence", "--path", &path, "--tick", "3", "--limit", "100000",
    ]);
    let heat = shown
        .lines()
        .filter(|line| line.starts_with("heat "))
        .count();
    assert!(heat > 0, "{shown}");
    assert_eq!(field(&shown, "heat_claims"), heat.to_string());
    assert_eq!(field(&shown, "commit"), field(&listed, "commit"));
    let changes = fields(&shown, "change")
        .into_iter()
        .filter(|change| *change != "none")
        .collect::<Vec<_>>();
    assert!(!changes.is_empty(), "{shown}");
    assert!(changes.iter().all(|change| events.contains(change)));

    // The limit shortens the lists and not what they are counted from.
    let limited = succeeded(&[
        "history", "evidence", "--path", &path, "--tick", "3", "--limit", "1",
    ]);
    assert_eq!(
        limited
            .lines()
            .filter(|line| line.starts_with("heat "))
            .count(),
        1
    );
    assert_eq!(field(&limited, "heat_claims"), heat.to_string());

    failed(&["history", "evidence", "--path", &path, "--tick", "9"]);
}

#[test]
fn a_v9_bundle_is_upgraded_and_goes_on() {
    let temp = TempDir::new("upgrade");
    let source = temp.join("v9");
    let path = temp.join("v10");
    succeeded(&[
        "run",
        "--history-format",
        "v9",
        "--seed",
        "3",
        "--ticks",
        "5",
        "--history",
        &source,
    ]);

    let upgraded = succeeded(&["upgrade-to-v10", "--source", &source, "--path", &path]);
    assert_eq!(field(&upgraded, "fork_tick"), "5");
    let proof = succeeded(&["upgrade-proof", "--path", &path]);
    for key in [
        "source_digest",
        "fork_tick",
        "legacy_references",
        "first_commit",
    ] {
        assert_eq!(field(&proof, key), field(&upgraded, key), "{key}");
    }
    let resumed = succeeded(&["resume", "--path", &path, "--ticks", "3"]);
    assert_eq!(field(&resumed, "tick"), "8");

    // Something the upgraded history did cites something it inherited.
    let listed = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "6", "--limit", "100000",
    ]);
    let cited = fields(&listed, "event").into_iter().find_map(|event| {
        let shown = succeeded(&["history", "event", "--path", &path, "--event", event]);
        fields(&shown, "cause")
            .into_iter()
            .find(|cause| cause.split('.').nth(1) == Some("4294967294"))
            .map(|cause| (event.to_owned(), cause.to_owned()))
    });
    let (event, cause) = cited.expect("an inherited cause");
    let inherited = succeeded(&["history", "event", "--path", &path, "--event", &cause]);
    assert_eq!(field(&inherited, "status"), "legacy");
    assert_eq!(field(&inherited, "trace"), cause.split('.').nth(3).unwrap());
    let parents = succeeded(&["history", "parents", "--path", &path, "--event", &event]);
    assert!(fields(&parents, "legacy_cause").contains(&cause.as_str()));

    let verified = succeeded(&["archive", "verify", "--full", "--path", &path]);
    assert_eq!(field(&verified, "archive_status"), "verified");
    // The first commit, at tick five, and three ticks.
    assert_eq!(field(&verified, "commits"), "4");

    // The bundle still opens, and a history that was not upgraded has no proof.
    succeeded(&["resume", "--path", &source, "--ticks", "0"]);
    failed(&["upgrade-to-v10", "--source", &source, "--path", &path]);
    let fresh = temp.join("fresh");
    create(&fresh, "1", "group");
    assert_eq!(
        field(&succeeded(&["upgrade-proof", "--path", &fresh]), "upgraded"),
        "false"
    );
}

#[test]
fn what_cannot_be_answered_is_refused() {
    let temp = TempDir::new("refusals");
    let path = temp.join("history");
    create(&path, "2", "group");

    let occupied = failed(&[
        "create",
        "--history-format",
        "v10",
        "--path",
        &path,
        "--ticks",
        "1",
    ]);
    assert!(occupied.contains("is not empty"), "{occupied}");
    failed(&["create", "--path", &temp.join("unnamed")]);

    let bundle = temp.join("bundle");
    succeeded(&[
        "save",
        "--history-format",
        "v9",
        "--ticks",
        "1",
        "--path",
        &bundle,
    ]);
    let v9 = failed(&["open", "--path", &bundle]);
    assert!(v9.contains("journal"), "{v9}");

    let address = failed(&["history", "event", "--path", &path, "--event", "3.1"]);
    assert!(address.contains("event address"), "{address}");
    let later = failed(&[
        "history",
        "event",
        "--path",
        &path,
        "--event",
        "9.1.1.1.1.0",
    ]);
    assert!(later.contains("tick 9"), "{later}");
    let absent = succeeded(&[
        "history",
        "event",
        "--path",
        &path,
        "--event",
        "1.4000000.1.1.1.0",
    ]);
    assert_eq!(field(&absent, "status"), "absent");
}

#[test]
fn help_names_the_history_commands() {
    let history = succeeded(&["history", "--help"]);
    for command in ["tick", "event", "parents", "ancestry", "children"] {
        assert!(history.contains(command), "{history}");
    }
    let verify = succeeded(&["archive", "verify", "--help"]);
    assert!(verify.contains("--full"), "{verify}");
    let create = succeeded(&["create", "--help"]);
    assert!(create.contains("--history-format"), "{create}");
}

#[test]
fn a_tick_is_listed_a_page_at_a_time() {
    let temp = TempDir::new("pages");
    let path = temp.join("history");
    create(&path, "4", "group");
    let whole = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "3", "--limit", "100000",
    ]);
    assert_eq!(field(&whole, "next"), "none");

    let first = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "3", "--limit", "2",
    ]);
    let after = field(&first, "next");
    let second = succeeded(&[
        "history", "tick", "--path", &path, "--tick", "3", "--limit", "2", "--after", after,
    ]);

    let all = fields(&whole, "event");
    assert_eq!(fields(&first, "event"), all[..2]);
    assert_eq!(fields(&second, "event"), all[2..4]);
    assert_eq!(field(&second, "events"), all.len().to_string());
}

/// New worlds are V10 (plan P11); V9 is asked for by name.
#[test]
fn run_and_save_make_v10_histories_unless_v9_is_asked_for() {
    let temp = TempDir::new("default-format");
    let saved = temp.join("saved");
    let made = succeeded(&["save", "--seed", "3", "--ticks", "4", "--path", &saved]);
    assert_eq!(field(&made, "format"), "v10");
    let resumed = succeeded(&["resume", "--path", &saved, "--ticks", "2"]);
    assert_eq!(field(&resumed, "format"), "v10");

    let transient = succeeded(&["run", "--seed", "3", "--ticks", "6"]);
    assert_eq!(field(&transient, "history_status"), "temporary");
    let kept = temp.join("kept");
    let retained = succeeded(&["run", "--seed", "3", "--ticks", "6", "--history", &kept]);
    assert_eq!(field(&retained, "history_status"), "retained");
    for key in ["continuation", "physical"] {
        assert_eq!(field(&transient, key), field(&retained, key), "{key}");
        assert_eq!(field(&transient, key), field(&resumed, key), "{key}");
    }

    // The world is V9's world. A V10 history does not carry V9's running
    // counters through a save, so only an unbroken run is compared by them.
    let legacy = succeeded(&[
        "run",
        "--seed",
        "3",
        "--ticks",
        "6",
        "--history-format",
        "v9",
    ]);
    for key in [
        "ticks",
        "physical_events",
        "mana_changes",
        "mana_total",
        "mana_maximum",
        "resolution_level",
    ] {
        assert_eq!(field(&legacy, key), field(&transient, key), "{key}");
    }

    // Nothing is written over.
    let occupied = failed(&["save", "--ticks", "1", "--path", &saved]);
    assert!(occupied.contains("is not empty"), "{occupied}");
    let file = temp.join("file");
    std::fs::write(&file, b"data").unwrap();
    let not_a_directory = failed(&["save", "--ticks", "1", "--path", &file]);
    assert!(
        not_a_directory.contains("not a directory"),
        "{not_a_directory}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"data");
}
