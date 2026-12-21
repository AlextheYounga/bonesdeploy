use std::fs;
use std::path::Path;

use anyhow::Result;
use e2e::unique_suffix;

// The Angular fixture must stay expandable into a project using the current
// Angular application builder, not the legacy browser builder. If the fixture
// drifts back to outputPath or an older builder, every Angular E2E run would
// exercise a build shape BonesDeploy no longer targets.
#[test]
fn angular_fixture_uses_the_current_application_builder() -> Result<()> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/angular.md");
    let output = e2e::target_dir().join(format!("fixture-consistency-{}", unique_suffix()));
    fs::create_dir_all(&output)?;

    let result = (|| {
        mdpack::unpack_from_path(&fixture, Some(&output), mdpack::UnpackOptions::default())
            .map_err(|error| anyhow::anyhow!("Failed to expand {}: {error}", fixture.display()))?;
        let workspace = fs::read_to_string(output.join("angular.json"))?;
        let package = fs::read_to_string(output.join("package.json"))?;
        let lock = fs::read_to_string(output.join("package-lock.json"))?;

        assert!(workspace.contains("\"builder\": \"@angular/build:application\""));
        assert!(workspace.contains("\"browser\": \"src/main.ts\""));
        assert!(!workspace.contains("outputPath"));
        assert!(package.contains("\"@angular/build\": \"20.3.16\""));
        assert!(lock.contains("node_modules/@angular/build"));
        Ok(())
    })();

    fs::remove_dir_all(&output)?;
    result
}

// The SvelteKit fixture must package the node adapter in its manifest, lock
// file, and Vite config so the E2E site can be served by a Node process. An
// adapter-auto fallback would pass the fixture through packaging but produce a
// build this deployment model cannot run.
#[test]
fn sveltekit_fixture_uses_the_node_adapter() -> Result<()> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/sveltekit.md");
    let output = e2e::target_dir().join(format!("fixture-consistency-{}", unique_suffix()));
    fs::create_dir_all(&output)?;

    let result = (|| {
        mdpack::unpack_from_path(&fixture, Some(&output), mdpack::UnpackOptions::default())
            .map_err(|error| anyhow::anyhow!("Failed to expand {}: {error}", fixture.display()))?;
        let package = fs::read_to_string(output.join("package.json"))?;
        let lock = fs::read_to_string(output.join("package-lock.json"))?;
        let config = fs::read_to_string(output.join("vite.config.ts"))?;

        assert!(package.contains("\"@sveltejs/adapter-node\""));
        assert!(!package.contains("\"@sveltejs/adapter-auto\""));
        assert!(lock.contains("node_modules/@sveltejs/adapter-node"));
        assert!(!lock.contains("node_modules/@sveltejs/adapter-auto"));
        assert!(config.contains("from '@sveltejs/adapter-node'"));
        assert!(!config.contains("from '@sveltejs/adapter-auto'"));
        Ok(())
    })();

    fs::remove_dir_all(&output)?;
    result
}
