//! User-level ACP installation records. Last selection is stored separately.
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};
use teshi_acp::registry::{OFFICIAL_REGISTRY_URL, Registry, RegistryAgent, ResolvedDistribution};

pub use teshi_acp::profile::AcpAgentProfile as InstalledAgent;

pub fn store_dir() -> Result<PathBuf> {
    teshi_acp::profile::store_dir()
}

pub fn load(root: &Path) -> Result<Vec<InstalledAgent>> {
    teshi_acp::profile::load(root)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    Updated,
    UpToDate,
    Skipped,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdateOutcome {
    pub id: String,
    pub status: UpdateStatus,
    pub previous_version: Option<String>,
    pub current_version: Option<String>,
    pub detail: Option<String>,
}

#[cfg(test)]
fn install(root: &Path, agent: &RegistryAgent) -> Result<InstalledAgent> {
    install_with_progress(root, agent, |_| {})
}

pub fn install_with_progress(
    root: &Path,
    agent: &RegistryAgent,
    mut on_progress: impl FnMut(&str),
) -> Result<InstalledAgent> {
    teshi_acp::profile::with_package_lock(root, &agent.id, || {
        let existing = load(root)?.into_iter().find(|item| item.id == agent.id);
        install_locked(root, agent, existing.as_ref(), None, &mut on_progress)
    })
}

pub fn fetch_and_update(root: &Path, id: Option<&str>) -> Result<Vec<UpdateOutcome>> {
    let registry = tokio::runtime::Runtime::new()?.block_on(
        teshi_acp::registry::fetch_registry(OFFICIAL_REGISTRY_URL, Duration::from_secs(30)),
    )?;
    update_from_registry(root, &registry, id)
}

pub fn auto_update_if_stale(root: &Path, interval: Duration) -> Result<Vec<UpdateOutcome>> {
    let installed = load(root)?;
    if installed.is_empty() {
        return Ok(Vec::new());
    }
    let marker = root.join("last_auto_update_check");
    if !should_check_auto_update(&marker, interval) {
        return Ok(Vec::new());
    }
    touch_auto_update_marker(&marker);
    let registry = tokio::runtime::Runtime::new()?.block_on(
        teshi_acp::registry::fetch_registry(OFFICIAL_REGISTRY_URL, Duration::from_secs(15)),
    )?;
    update_from_registry(root, &registry, None)
}

fn should_check_auto_update(marker: &Path, interval: Duration) -> bool {
    let Ok(meta) = fs::metadata(marker) else {
        return true;
    };
    let Ok(modified) = meta.modified() else {
        return true;
    };
    match modified.elapsed() {
        Ok(elapsed) => elapsed >= interval,
        Err(_) => true,
    }
}

fn touch_auto_update_marker(marker: &Path) {
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(marker, b"");
}

pub fn update_from_registry(
    root: &Path,
    registry: &Registry,
    id: Option<&str>,
) -> Result<Vec<UpdateOutcome>> {
    let installed = load(root)?;
    let targets: Vec<InstalledAgent> = match id {
        Some(target_id) => {
            teshi_acp::profile::validate_id(target_id)?;
            let found = installed
                .into_iter()
                .find(|item| item.id == target_id)
                .with_context(|| format!("ACP Agent {target_id} is not installed"))?;
            vec![found]
        }
        None => installed,
    };

    let mut outcomes = Vec::with_capacity(targets.len());
    for current in targets {
        let Some(agent) = registry.lookup(&current.id) else {
            if id.is_some() {
                bail!("ACP Agent {} was not found in the ACP Registry", current.id);
            }
            outcomes.push(UpdateOutcome {
                id: current.id,
                status: UpdateStatus::Skipped,
                previous_version: current.managed_version.clone(),
                current_version: current.managed_version,
                detail: Some("not present in ACP Registry".into()),
            });
            continue;
        };

        if let Some(target_ver) = &agent.version
            && current.managed_version.as_deref() == Some(target_ver.as_str())
            && current.program.is_file()
        {
            outcomes.push(UpdateOutcome {
                id: current.id,
                status: UpdateStatus::UpToDate,
                previous_version: current.managed_version.clone(),
                current_version: current.managed_version,
                detail: None,
            });
            continue;
        }

        let target_id = current.id.clone();
        let updated = teshi_acp::profile::with_package_lock(root, &target_id, || {
            let refreshed = load(root)?
                .into_iter()
                .find(|item| item.id == target_id)
                .unwrap_or(current);
            install_locked(root, agent, Some(&refreshed), None, &mut |_| {})
        })?;
        outcomes.push(UpdateOutcome {
            id: updated.id,
            status: UpdateStatus::Updated,
            previous_version: updated.previous_version,
            current_version: updated.managed_version,
            detail: None,
        });
    }
    Ok(outcomes)
}

pub fn rollback(root: &Path, id: &str) -> Result<InstalledAgent> {
    teshi_acp::profile::with_package_lock(root, id, || {
        let mut current = load(root)?
            .into_iter()
            .find(|item| item.id == id)
            .with_context(|| format!("ACP Agent {id} is not installed"))?;
        let previous_program = current
            .previous_program
            .clone()
            .with_context(|| format!("ACP Agent {id} has no previous version to roll back to"))?;
        if !previous_program.is_file() {
            bail!(
                "previous executable for ACP Agent {id} is missing at {}",
                previous_program.display()
            );
        }

        let rolled_back_from_version = current.managed_version.clone();
        let rolled_back_from_program = current.program.clone();
        let rolled_back_from_args = current.args.clone();

        current.program = previous_program;
        current.args = std::mem::replace(&mut current.previous_args, rolled_back_from_args);
        current.managed_version = current.previous_version.take();
        current.previous_version = rolled_back_from_version;
        current.previous_program = Some(rolled_back_from_program);

        record(root, current)
    })
}

fn version_dir_name(agent: &RegistryAgent) -> String {
    let raw = agent.version.as_deref().unwrap_or("unversioned").trim();
    let sanitized: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.chars().all(|c| c == '.') {
        "unversioned".into()
    } else {
        sanitized
    }
}

fn install_locked(
    root: &Path,
    agent: &RegistryAgent,
    existing: Option<&InstalledAgent>,
    binary_payload_override: Option<&[u8]>,
    on_progress: &mut dyn FnMut(&str),
) -> Result<InstalledAgent> {
    let platform = teshi_acp::registry::current_platform()?;
    let distribution = agent.resolve_for_platform(&platform)?;
    let package_root = root.join("packages").join(&agent.id);
    let ver_dir = version_dir_name(agent);
    let target = package_root.join("versions").join(&ver_dir);
    let staging = package_root.join("staging").join(&ver_dir);
    let mut installed = match distribution {
        ResolvedDistribution::Binary(binary) => match binary_payload_override {
            Some(bytes) => {
                install_binary_payload(&target, &staging, binary, agent, bytes, on_progress)?
            }
            None => install_binary(&target, &staging, binary, agent, on_progress)?,
        },
        ResolvedDistribution::Npx { package, args } => {
            on_progress("Installing npm package...");
            fs::create_dir_all(&target)?;
            let output = Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
                .args([
                    "install",
                    "--prefix",
                    &target.to_string_lossy(),
                    "--",
                    package,
                ])
                .output()
                .context("launch npm to install Registry package")?;
            if !output.status.success() {
                bail!("npm install failed: {}", output.status);
            }
            let package_name = package
                .rfind('@')
                .filter(|index| *index > 0)
                .map_or(package, |index| &package[..index]);
            let metadata: serde_json::Value = serde_json::from_slice(
                &fs::read(
                    target
                        .join("node_modules")
                        .join(package_name)
                        .join("package.json"),
                )
                .context("installed npm package metadata missing")?,
            )?;
            let binary_name = match &metadata["bin"] {
                serde_json::Value::String(_) => package_name.rsplit('/').next(),
                serde_json::Value::Object(bins) if bins.len() == 1 => {
                    bins.keys().next().map(String::as_str)
                }
                serde_json::Value::Object(bins) => bins
                    .keys()
                    .find(|name| *name == package_name.rsplit('/').next().unwrap_or(""))
                    .map(String::as_str),
                _ => None,
            }
            .context("Registry npm package has no unambiguous executable")?;
            let executable = target
                .join("node_modules")
                .join(".bin")
                .join(if cfg!(windows) {
                    format!("{binary_name}.cmd")
                } else {
                    binary_name.into()
                });
            if !executable.is_file() {
                bail!("installed npm executable is missing");
            }
            InstalledAgent {
                id: agent.id.clone(),
                name: agent.name.clone().unwrap_or_else(|| agent.id.clone()),
                program: executable,
                args: args.to_vec(),
                env: package_env(agent.distribution.npx.as_ref()),
                env_from: HashMap::new(),
                runtime_mode: teshi_acp::RuntimeMode::Auto,
                managed_version: agent.version.clone(),
                ..Default::default()
            }
        }
        ResolvedDistribution::Uvx { package, args } => {
            on_progress("Installing uv tool...");
            let bin = target.join("bin");
            fs::create_dir_all(&bin)?;
            let mut env = HashMap::new();
            env.insert(
                "UV_TOOL_DIR".into(),
                target.join("tools").to_string_lossy().into_owned(),
            );
            env.insert("UV_TOOL_BIN_DIR".into(), bin.to_string_lossy().into_owned());
            let output = Command::new("uv")
                .args(["tool", "install", package])
                .envs(&env)
                .output()
                .context("launch uv to install Registry package")?;
            if !output.status.success() {
                bail!("uv tool install failed: {}", output.status);
            }
            let name = package.split(['@', '=']).next().unwrap_or(package);
            let executable = bin.join(if cfg!(windows) {
                format!("{name}.exe")
            } else {
                name.into()
            });
            if !executable.is_file() {
                bail!("uv installed package but executable {name} was not found");
            }
            InstalledAgent {
                id: agent.id.clone(),
                name: agent.name.clone().unwrap_or_else(|| agent.id.clone()),
                program: executable,
                args: args.to_vec(),
                env: {
                    env.extend(package_env(agent.distribution.uvx.as_ref()));
                    env
                },
                env_from: HashMap::new(),
                runtime_mode: teshi_acp::RuntimeMode::Auto,
                managed_version: agent.version.clone(),
                ..Default::default()
            }
        }
    };

    if let Some(prev) = existing {
        installed.runtime_mode = prev.runtime_mode;
        installed.env_from = prev.env_from.clone();
        installed.system_program = prev.system_program.clone();
        installed.system_args = prev.system_args.clone();
        if prev.program != installed.program || prev.managed_version != installed.managed_version {
            installed.previous_version = prev.managed_version.clone();
            installed.previous_program = Some(prev.program.clone());
            installed.previous_args = prev.args.clone();
        } else {
            installed.previous_version = prev.previous_version.clone();
            installed.previous_program = prev.previous_program.clone();
            installed.previous_args = prev.previous_args.clone();
        }
    }

    record(root, installed)
}

fn package_env(
    package: Option<&teshi_acp::registry::PackageDistribution>,
) -> HashMap<String, String> {
    package
        .and_then(|package| package.extra.get("env"))
        .and_then(serde_json::Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn record(root: &Path, installed: InstalledAgent) -> Result<InstalledAgent> {
    teshi_acp::profile::upsert(root, installed)
}

pub fn add_custom(root: &Path, id: &str, argv: &[String]) -> Result<InstalledAgent> {
    teshi_acp::profile::validate_id(id)?;
    let (program, args) = argv.split_first().context("custom ACP command is empty")?;
    let executable = teshi_acp::profile::resolve_program(Path::new(program))?;
    record(
        root,
        InstalledAgent {
            id: id.into(),
            name: id.into(),
            program: executable,
            args: args.to_vec(),
            env: HashMap::new(),
            env_from: HashMap::new(),
            runtime_mode: teshi_acp::RuntimeMode::Managed,
            ..Default::default()
        },
    )
}

fn install_binary(
    target: &Path,
    staging: &Path,
    binary: &teshi_acp::registry::BinaryTarget,
    agent: &RegistryAgent,
    on_progress: &mut dyn FnMut(&str),
) -> Result<InstalledAgent> {
    let command = Path::new(&binary.cmd);
    if command.is_absolute()
        || command.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        bail!("unsafe Registry command path");
    }
    let url = reqwest::Url::parse(&binary.archive).context("invalid Registry archive URL")?;
    if url.scheme() != "https" {
        bail!("Registry archive must use HTTPS");
    }
    on_progress("Connecting...");
    let bytes = tokio::runtime::Runtime::new()?
        .block_on(async {
            let mut resp = reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()?
                .get(url)
                .send()
                .await?
                .error_for_status()?;
            let total = resp.content_length();
            let mut buf = Vec::with_capacity(total.unwrap_or(0) as usize);
            let mut last_reported_pct: Option<u64> = None;
            let mut last_reported_bytes: u64 = 0;
            while let Some(chunk) = resp.chunk().await? {
                buf.extend_from_slice(&chunk);
                let downloaded = buf.len() as u64;
                if let Some(total) = total.filter(|t| *t > 0) {
                    let pct = (downloaded * 100 / total).min(100);
                    if last_reported_pct != Some(pct) {
                        last_reported_pct = Some(pct);
                        on_progress(&format!(
                            "Downloading {pct}% ({:.1}/{:.1} MB)",
                            downloaded as f64 / (1024.0 * 1024.0),
                            total as f64 / (1024.0 * 1024.0)
                        ));
                    }
                } else if downloaded.saturating_sub(last_reported_bytes) >= 256 * 1024 {
                    last_reported_bytes = downloaded;
                    on_progress(&format!(
                        "Downloading {:.1} MB...",
                        downloaded as f64 / (1024.0 * 1024.0)
                    ));
                }
            }
            Ok::<Vec<u8>, reqwest::Error>(buf)
        })
        .context("download Registry archive")?;
    install_binary_payload(target, staging, binary, agent, &bytes, on_progress)
}

fn url_basename(url: &str) -> Option<&str> {
    let without_query = url.split(['?', '#']).next()?;
    without_query.rsplit('/').next().filter(|s| !s.is_empty())
}

fn install_binary_payload(
    target: &Path,
    staging: &Path,
    binary: &teshi_acp::registry::BinaryTarget,
    agent: &RegistryAgent,
    bytes: &[u8],
    on_progress: &mut dyn FnMut(&str),
) -> Result<InstalledAgent> {
    let command = Path::new(&binary.cmd);
    if let Some(expected) = &binary.sha256 {
        on_progress("Verifying SHA-256...");
        let actual = hex::encode(Sha256::digest(bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            bail!("Registry archive SHA-256 mismatch");
        }
    }
    on_progress("Extracting archive...");
    if staging.exists() {
        fs::remove_dir_all(staging)?;
    }
    fs::create_dir_all(staging)?;
    let archive_result: Result<()> = if binary.archive.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(io::Cursor::new(&bytes))?;
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index)?;
            let relative = entry.enclosed_name().context("unsafe archive path")?;
            let destination = staging.join(relative);
            if entry.is_dir() {
                fs::create_dir_all(&destination)?;
            } else {
                fs::create_dir_all(destination.parent().unwrap())?;
                io::copy(&mut entry, &mut fs::File::create(destination)?)?;
            }
        }
        Ok(())
    } else if binary.archive.ends_with(".tar.gz") || binary.archive.ends_with(".tgz") {
        let decoder = flate2::read::GzDecoder::new(io::Cursor::new(&bytes));
        let mut archive = tar::Archive::new(decoder);
        for entry in archive.entries()? {
            let mut entry = entry?;
            if entry.header().entry_type().is_file() || entry.header().entry_type().is_dir() {
                entry.unpack_in(staging)?;
            } else {
                bail!("unsupported archive entry type");
            }
        }
        Ok(())
    } else if binary.archive.ends_with(".exe")
        || url_basename(&binary.archive)
            .is_some_and(|name| command.file_name().and_then(|f| f.to_str()) == Some(name))
    {
        let destination = staging.join(command);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&destination, bytes)?;
        Ok(())
    } else {
        bail!("unsupported Registry archive format");
    };
    archive_result?;
    let executable = staging.join(command);
    if !executable.is_file() {
        bail!("Registry executable missing from archive: {}", binary.cmd);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&executable)?.permissions();
        permissions.set_mode(permissions.mode() | 0o700);
        fs::set_permissions(&executable, permissions)?;
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    if target.exists() {
        fs::remove_dir_all(target)?;
    }
    fs::rename(staging, target)?;
    Ok(InstalledAgent {
        id: agent.id.clone(),
        name: agent.name.clone().unwrap_or_else(|| agent.id.clone()),
        program: target.join(command),
        args: binary.args.clone(),
        env: HashMap::new(),
        env_from: HashMap::new(),
        runtime_mode: teshi_acp::RuntimeMode::Auto,
        managed_version: agent.version.clone(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest_round_trip_does_not_select_agent() {
        let root = tempfile::tempdir().unwrap();
        let agent = InstalledAgent {
            id: "sample".into(),
            name: "Sample".into(),
            program: "sample".into(),
            args: vec!["acp".into()],
            env: HashMap::new(),
            env_from: HashMap::new(),
            ..Default::default()
        };
        record(root.path(), agent.clone()).unwrap();
        assert_eq!(load(root.path()).unwrap(), vec![agent]);
    }
    #[test]
    fn rejects_registry_path_ids() {
        let root = tempfile::tempdir().unwrap();
        let registry = teshi_acp::registry::Registry::parse(
            r#"{"agents":[{"id":"../escape","distribution":{"npx":{"package":"x"}}}]}"#,
        )
        .unwrap();
        assert!(install(root.path(), &registry.agents[0]).is_err());
        assert!(load(root.path()).unwrap().is_empty());
    }

    #[test]
    fn failed_binary_install_never_becomes_installed() {
        let root = tempfile::tempdir().unwrap();
        let platform = teshi_acp::registry::current_platform().unwrap();
        let json = format!(
            r#"{{"agents":[{{"id":"bad","distribution":{{"binary":{{"{platform}":{{"archive":"https://example.invalid/agent.zip","cmd":"../escape"}}}}}}}}]}}"#
        );
        let registry = teshi_acp::registry::Registry::parse(&json).unwrap();
        assert!(
            install(root.path(), &registry.agents[0])
                .unwrap_err()
                .to_string()
                .contains("unsafe Registry command")
        );
        assert!(load(root.path()).unwrap().is_empty());
    }

    #[test]
    fn explicit_custom_command_is_recorded() {
        let root = tempfile::tempdir().unwrap();
        let executable = root
            .path()
            .join(if cfg!(windows) { "agent.exe" } else { "agent" });
        fs::write(&executable, b"").unwrap();
        let argv = vec![executable.to_string_lossy().into_owned(), "acp".into()];
        let installed = add_custom(root.path(), "custom", &argv).unwrap();
        assert_eq!(installed.program, executable);
        assert_eq!(installed.args, ["acp"]);
        assert_eq!(load(root.path()).unwrap(), vec![installed]);
    }

    #[test]
    fn verified_registry_zip_produces_launchable_record() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let mut archive = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        archive
            .start_file("agent.exe", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"fixture executable").unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        let digest = hex::encode(Sha256::digest(&bytes));
        let registry = teshi_acp::registry::Registry::parse(&format!(
            r#"{{"agents":[{{"id":"fixture","name":"Fixture","distribution":{{"binary":{{"windows-x86_64":{{"archive":"https://example.invalid/fixture.zip","cmd":"agent.exe","args":["acp"],"sha256":"{digest}"}}}}}}}}]}}"#
        )).unwrap();
        let binary = registry.agents[0]
            .distribution
            .binary
            .as_ref()
            .unwrap()
            .get("windows-x86_64")
            .unwrap();
        let target = root
            .path()
            .join("packages")
            .join("fixture")
            .join("versions")
            .join("unversioned");
        let staging = root
            .path()
            .join("packages")
            .join("fixture")
            .join("staging")
            .join("unversioned");
        let installed = install_binary_payload(
            &target,
            &staging,
            binary,
            &registry.agents[0],
            &bytes,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(installed.program, target.join("agent.exe"));
        assert_eq!(installed.args, ["acp"]);
        assert_eq!(fs::read(&installed.program).unwrap(), b"fixture executable");
        let mut corrupted = bytes;
        corrupted[0] ^= 1;
        assert!(
            install_binary_payload(
                &target,
                &staging,
                binary,
                &registry.agents[0],
                &corrupted,
                &mut |_| {}
            )
            .unwrap_err()
            .to_string()
            .contains("SHA-256 mismatch")
        );
        assert_eq!(fs::read(&installed.program).unwrap(), b"fixture executable");
    }

    #[test]
    fn versioned_install_and_rollback_preserve_previous_binary() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let make_zip = |payload: &[u8]| {
            let mut archive = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            archive
                .start_file("agent.exe", zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(payload).unwrap();
            let bytes = archive.finish().unwrap().into_inner();
            let digest = hex::encode(Sha256::digest(&bytes));
            (bytes, digest)
        };
        let platform = teshi_acp::registry::current_platform().unwrap();
        let (v1_bytes, v1_sha) = make_zip(b"v1-bin");
        let (v2_bytes, v2_sha) = make_zip(b"v2-bin");

        let reg_v1 = teshi_acp::registry::Registry::parse(&format!(
            r#"{{"agents":[{{"id":"fixture","name":"Fixture","version":"1.0.0","distribution":{{"binary":{{"{platform}":{{"archive":"https://example.invalid/v1.zip","cmd":"agent.exe","sha256":"{v1_sha}"}}}}}}}}]}}"#
        ))
        .unwrap();
        let reg_v2 = teshi_acp::registry::Registry::parse(&format!(
            r#"{{"agents":[{{"id":"fixture","name":"Fixture","version":"2.0.0","distribution":{{"binary":{{"{platform}":{{"archive":"https://example.invalid/v2.zip","cmd":"agent.exe","sha256":"{v2_sha}"}}}}}}}}]}}"#
        ))
        .unwrap();

        let first = install_locked(
            root.path(),
            &reg_v1.agents[0],
            None,
            Some(&v1_bytes),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(first.managed_version.as_deref(), Some("1.0.0"));
        assert!(
            first
                .program
                .ends_with(Path::new("versions").join("1.0.0").join("agent.exe"))
        );

        let second = install_locked(
            root.path(),
            &reg_v2.agents[0],
            Some(&first),
            Some(&v2_bytes),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(second.managed_version.as_deref(), Some("2.0.0"));
        assert_eq!(second.previous_version.as_deref(), Some("1.0.0"));
        assert_eq!(second.previous_program.as_ref(), Some(&first.program));
        // v1 binary remains intact on disk
        assert_eq!(fs::read(&first.program).unwrap(), b"v1-bin");
        assert_eq!(fs::read(&second.program).unwrap(), b"v2-bin");

        let rolled_back = rollback(root.path(), "fixture").unwrap();
        assert_eq!(rolled_back.managed_version.as_deref(), Some("1.0.0"));
        assert_eq!(rolled_back.program, first.program);
        assert_eq!(rolled_back.previous_version.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn auto_update_marker_throttles_recent_checks() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("last_auto_update_check");
        assert!(should_check_auto_update(&marker, Duration::from_secs(3600)));
        touch_auto_update_marker(&marker);
        assert!(!should_check_auto_update(
            &marker,
            Duration::from_secs(3600)
        ));
        assert!(should_check_auto_update(&marker, Duration::ZERO));
    }

    #[test]
    fn raw_exe_binary_payload_installs_cleanly() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"MZ-fake-cli-windows-x64";
        let digest = hex::encode(Sha256::digest(bytes));
        let registry = teshi_acp::registry::Registry::parse(&format!(
            r#"{{"agents":[{{"id":"antigravity-acp","name":"Google Antigravity","version":"1.5.29","distribution":{{"binary":{{"windows-x86_64":{{"archive":"https://example.invalid/cli_windows_x64.exe","cmd":"./cli_windows_x64.exe","args":["acp"],"sha256":"{digest}"}}}}}}}}]}}"#
        ))
        .unwrap();
        let binary = registry.agents[0]
            .distribution
            .binary
            .as_ref()
            .unwrap()
            .get("windows-x86_64")
            .unwrap();
        let target = root
            .path()
            .join("packages")
            .join("antigravity-acp")
            .join("versions")
            .join("1.5.29");
        let staging = root
            .path()
            .join("packages")
            .join("antigravity-acp")
            .join("staging")
            .join("1.5.29");
        let installed = install_binary_payload(
            &target,
            &staging,
            binary,
            &registry.agents[0],
            bytes,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(installed.managed_version.as_deref(), Some("1.5.29"));
        assert_eq!(fs::read(&installed.program).unwrap(), bytes);
    }
}
