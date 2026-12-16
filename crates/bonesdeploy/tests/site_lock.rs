use bonesdeploy::infra::site_lock::guard_command;

#[test]
fn guard_command_holds_the_shared_site_lock_until_stdin_closes() {
    let guard = guard_command("atlas");

    assert!(guard.command.contains("flock -n 9"), "the lock must be taken non-blocking: {}", guard.command);
    assert!(guard.command.contains("cat >/dev/null"), "the guard must wait for stdin EOF: {}", guard.command);
    assert!(
        guard.command.contains("Another deployment is running for atlas."),
        "a busy lock must explain itself: {}",
        guard.command
    );
    assert!(
        guard.command.contains(".atlas.deployment.lock"),
        "the CLI must hold the lock file BonesRemote owns: {}",
        guard.command
    );
}

#[test]
fn guard_command_signals_readiness_through_a_fresh_marker_per_attempt() {
    let first = guard_command("atlas");
    let second = guard_command("atlas");

    for marker in [&first.marker, &second.marker] {
        assert!(marker.starts_with("/run/bonesdeploy-atlas-rebuild-"), "{marker}");
        assert!(marker.ends_with(".lock-ready"), "{marker}");
    }
    assert_ne!(first.marker, second.marker, "a stale ready-marker must never confirm a new attempt");
    assert!(first.command.contains(&first.marker), "the guard must create the marker it reports: {}", first.command);
}
