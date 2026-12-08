use anyhow::Result;
use bonesdeploy_core::config::build_env;
use std::collections::BTreeMap;

#[test]
fn config_build_environment_rejects_reserved_names_and_controls() -> Result<()> {
    let allowed = BTreeMap::from([
        ("NEXT_PUBLIC_API_URL".to_owned(), "https://example.test".to_owned()),
        ("_PRIVATE_BUT_PUBLIC".to_owned(), "ok".to_owned()),
    ]);
    build_env::validate_entries(&allowed)?;

    for (key, value) in [("bad-key", "value"), ("BONES_INTERNAL", "value"), ("SAFE_NAME", "line\nbreak")] {
        let entry = BTreeMap::from([(key.to_owned(), value.to_owned())]);
        assert!(build_env::validate_entries(&entry).is_err(), "accepted invalid build input {key}");
    }
    Ok(())
}
