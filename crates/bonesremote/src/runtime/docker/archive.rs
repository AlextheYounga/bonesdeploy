use anyhow::{Context, Result, ensure};
use bonesdeploy_core::artifact::ComposeImage;
use serde::{Deserialize, de::IgnoredAny};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const MAX_METADATA_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Deserialize)]
// Match Docker's spelling exactly so the validator and Docker read the same fields.
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
struct SavedImage {
    config: String,
    repo_tags: Vec<String>,
    #[serde(rename = "Layers")]
    _layers: Option<IgnoredAny>,
    #[serde(rename = "Parent")]
    _parent: Option<IgnoredAny>,
    #[serde(rename = "LayerSources")]
    _layer_sources: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct ImageConfig {
    os: String,
    architecture: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OciIndex {
    manifests: Vec<OciDescriptor>,
    #[serde(rename = "schemaVersion")]
    _schema_version: Option<IgnoredAny>,
    #[serde(rename = "mediaType")]
    _media_type: Option<IgnoredAny>,
    #[serde(rename = "artifactType")]
    _artifact_type: Option<IgnoredAny>,
    #[serde(rename = "subject")]
    _subject: Option<IgnoredAny>,
    #[serde(rename = "annotations")]
    _annotations: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OciDescriptor {
    digest: String,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
    #[serde(rename = "mediaType")]
    _media_type: Option<IgnoredAny>,
    #[serde(rename = "artifactType")]
    _artifact_type: Option<IgnoredAny>,
    #[serde(rename = "size")]
    _size: Option<IgnoredAny>,
    #[serde(rename = "platform")]
    _platform: Option<IgnoredAny>,
    #[serde(rename = "urls")]
    _urls: Option<IgnoredAny>,
    #[serde(rename = "data")]
    _data: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OciManifest {
    config: OciDescriptor,
    #[serde(rename = "schemaVersion")]
    _schema_version: Option<IgnoredAny>,
    #[serde(rename = "mediaType")]
    _media_type: Option<IgnoredAny>,
    #[serde(rename = "artifactType")]
    _artifact_type: Option<IgnoredAny>,
    #[serde(rename = "layers")]
    _layers: Option<IgnoredAny>,
    #[serde(rename = "subject")]
    _subject: Option<IgnoredAny>,
    #[serde(rename = "annotations")]
    _annotations: Option<IgnoredAny>,
}

pub(super) struct ImageIds {
    classic: String,
    oci: Option<String>,
}

impl ImageIds {
    pub(super) fn contains(&self, image_id: &str) -> bool {
        self.classic == image_id || self.oci.as_deref() == Some(image_id)
    }

    pub(super) fn has_oci_id(&self) -> bool {
        self.oci.is_some()
    }
}

/// Docker can read the classic manifest or the OCI index, depending on its
/// image store. Verify that both give the same names to the same contents.
pub(super) fn validate(file: &mut File, images: &[ComposeImage]) -> Result<BTreeMap<String, ImageIds>> {
    let mut archive = ArchiveMetadata::read(file)?;
    let expected: BTreeSet<&str> = images.iter().map(|image| image.tag.as_str()).collect();
    let mut imported = archive.classic_images(&expected)?;
    archive.validate_repositories(&expected)?;
    archive.validate_oci_images(&mut imported)?;
    for image in images {
        let id = image.image_id.as_deref().context("Compose image ID is missing")?;
        ensure!(imported[&image.tag].contains(id), "Compose archive image ID does not match {}", image.tag);
    }
    Ok(imported)
}

struct ArchiveMetadata<'a> {
    file: &'a mut File,
    entries: BTreeMap<String, (u64, u64)>,
}

impl<'a> ArchiveMetadata<'a> {
    fn read(file: &'a mut File) -> Result<Self> {
        let mut entries = BTreeMap::new();
        for entry in tar::Archive::new(&mut *file).entries_with_seek()? {
            let entry = entry?;
            let path = entry.path()?;
            let name = path.to_str().context("Non-UTF-8 Docker archive path")?;
            let name = name.strip_prefix("./").unwrap_or(name);
            let file_type = entry.header().entry_type();
            let name = if file_type.is_dir() { name.trim_end_matches('/') } else { name };
            if file_type.is_dir() && matches!(name, "" | ".") {
                continue;
            }
            ensure!(
                !name.split('/').any(|part| matches!(part, "" | "." | "..")),
                "Invalid Docker archive path: {name}"
            );
            if file_type.is_dir() {
                continue;
            }
            ensure!(file_type.is_file(), "Unexpected Docker archive entry type at {name}");
            let previous = entries.insert(name.to_owned(), (entry.raw_file_position(), entry.size()));
            ensure!(previous.is_none(), "Duplicate Docker archive file: {name}");
        }
        Ok(Self { file, entries })
    }

    fn contents(&mut self, name: &str) -> Result<Vec<u8>> {
        let &(offset, size) = self.entries.get(name).with_context(|| format!("Docker archive is missing {name}"))?;
        ensure!(size <= MAX_METADATA_BYTES, "Docker archive metadata is too large: {name}");
        self.file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        (&mut *self.file).take(size).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size, "Truncated Docker archive metadata: {name}");
        Ok(bytes)
    }

    fn classic_images(&mut self, expected: &BTreeSet<&str>) -> Result<BTreeMap<String, ImageIds>> {
        let saved: Vec<SavedImage> = serde_json::from_slice(&self.contents("manifest.json")?)?;
        let mut imported = BTreeMap::new();
        for image in saved {
            ensure!(!image.repo_tags.is_empty(), "Docker archive contains an untagged image");
            let config = self.contents(&image.config)?;
            let identity = sha256(&config);
            let config: ImageConfig = serde_json::from_slice(&config)?;
            ensure!(
                config.os == "linux" && config.architecture == "amd64",
                "Docker archive contains an image outside linux/amd64"
            );
            for tag in image.repo_tags {
                let tag = tag.strip_prefix("docker.io/").unwrap_or(&tag);
                ensure!(expected.contains(tag), "Unexpected Docker archive tag: {tag}");
                let previous = imported.insert(tag.to_owned(), ImageIds { classic: identity.clone(), oci: None });
                ensure!(previous.is_none(), "Duplicate Docker archive tag: {tag}");
            }
        }
        ensure!(imported.len() == expected.len(), "Docker archive is missing declared tags");
        Ok(imported)
    }

    fn validate_repositories(&mut self, expected: &BTreeSet<&str>) -> Result<()> {
        if self.entries.contains_key("repositories") {
            let names: BTreeMap<String, BTreeMap<String, String>> =
                serde_json::from_slice(&self.contents("repositories")?)?;
            for (repository, tags) in names {
                let repository = repository.strip_prefix("docker.io/").unwrap_or(&repository);
                for tag in tags.keys() {
                    let name = format!("{repository}:{tag}");
                    ensure!(expected.contains(name.as_str()), "Unexpected Docker archive repository tag: {name}");
                }
            }
        }
        Ok(())
    }

    fn validate_oci_images(&mut self, imported: &mut BTreeMap<String, ImageIds>) -> Result<()> {
        if !self.entries.contains_key("index.json") {
            ensure!(!self.entries.contains_key("oci-layout"), "Docker archive OCI layout has no index");
            return Ok(());
        }
        let index: OciIndex = serde_json::from_slice(&self.contents("index.json")?)?;
        let mut subjects = Vec::new();
        for descriptor in index.manifests {
            let annotations = &descriptor.annotations;
            let reference = annotations.get("org.opencontainers.image.ref.name");
            let Some(name) = annotations.get("io.containerd.image.name") else {
                let subject = annotations.get("io.containerd.manifest.subject");
                ensure!(reference.is_none(), "Docker archive OCI entry has no full image name");
                subjects.push(subject.context("Docker archive OCI image is untagged")?.to_owned());
                continue;
            };
            let tag = name.strip_prefix("docker.io/").unwrap_or(name);
            let image = imported.get_mut(tag).with_context(|| format!("Unexpected Docker archive OCI tag: {name}"))?;
            let suffix = tag.rsplit_once(':').map(|(_, value)| value);
            ensure!(
                reference.is_none_or(|reference| Some(reference.as_str()) == suffix || reference == name),
                "Conflicting Docker archive OCI reference for {tag}"
            );
            let digest = descriptor.digest.strip_prefix("sha256:").context("Invalid Docker archive OCI digest")?;
            let manifest = self.contents(&format!("blobs/sha256/{digest}"))?;
            ensure!(sha256(&manifest) == descriptor.digest, "Docker archive OCI manifest digest mismatch for {tag}");
            let manifest: OciManifest = serde_json::from_slice(&manifest)?;
            ensure!(
                manifest.config.digest == image.classic,
                "Docker archive OCI image differs from Docker image {tag}"
            );
            ensure!(image.oci.replace(descriptor.digest).is_none(), "Duplicate Docker archive OCI tag: {tag}");
        }
        ensure!(
            imported.values().all(|image| image.oci.is_some()),
            "Docker archive OCI index is missing declared tags"
        );
        for subject in subjects {
            ensure!(
                imported.values().any(|image| image.oci.as_deref() == Some(&subject)),
                "Docker archive OCI attachment is unrelated to any declared image"
            );
        }
        Ok(())
    }
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
