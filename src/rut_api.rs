//! Rutter package manifests and local/remote registry management.
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub target: Option<String>,
    pub dependencies: BTreeMap<String, String>,
}

pub fn valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn valid_version(s: &str) -> bool {
    let parts: Vec<_> = s.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn version_key(s: &str) -> Option<(u64, u64, u64)> {
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn rutter_home() -> Result<PathBuf, String> {
    std::env::var_os("RUTTER_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|p| PathBuf::from(p).join(".rutter"))
        })
        .ok_or_else(|| "RUTTER_HOME or a user home directory is required".to_string())
}

fn registry_root() -> Result<PathBuf, String> {
    Ok(rutter_home()?.join("registry"))
}

fn configured_registry() -> Result<String, String> {
    if let Some(value) = std::env::var("RUTTER_REGISTRY").ok() {
        let trimmed = value.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }
    Ok(registry_root()?.to_string_lossy().to_string())
}

fn is_remote_registry(base: &str) -> bool {
    base.starts_with("http://")
        || base.starts_with("https://")
        || base.starts_with("HTTP://")
        || base.starts_with("HTTPS://")
}

fn fetch_text(url: &str) -> Result<String, String> {
    if url.starts_with("https://") || url.starts_with("HTTPS://") {
        let output = Command::new("curl")
            .args(["-fsSL", "--max-time", "15", url])
            .output()
            .map_err(|e| format!("Registry request failed to start: {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("Registry request failed: {}", output.status)
            } else {
                format!("Registry request failed: {err}")
            });
        }
        return String::from_utf8(output.stdout).map_err(|e| e.to_string());
    }
    if url.starts_with("http://") || url.starts_with("HTTP://") {
        let output = Command::new("curl")
            .args(["-fsSL", "--max-time", "15", url])
            .output();
        if let Ok(output) = output {
            if output.status.success() {
                return String::from_utf8(output.stdout).map_err(|e| e.to_string());
            }
        }
        // Fallback: use PowerShell for plain HTTP on systems without curl.
        let script = format!(
            "(Invoke-WebRequest -UseBasicParsing -Uri '{}').Content",
            url.replace('\'', "''")
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .map_err(|e| format!("Registry request failed: {e}"))?;
        if !output.status.success() {
            return Err("Registry request failed".into());
        }
        return String::from_utf8(output.stdout).map_err(|e| e.to_string());
    }
    Err("Only http:// and https:// registries are supported".into())
}

fn cache_root() -> Result<PathBuf, String> {
    Ok(rutter_home()?.join("cache").join("registry"))
}

fn download_remote_package(base: &str, name: &str, version: &str) -> Result<PathBuf, String> {
    let dest = cache_root()?.join(name).join(version);
    if dest.join("src/lib.rt").is_file() && dest.join("Rutter.toml").is_file() {
        return Ok(dest);
    }
    let base = base.trim_end_matches('/');
    let manifest_text = fetch_text(&format!("{base}/{name}/{version}/Rutter.toml"))?;
    let lib_text = fetch_text(&format!("{base}/{name}/{version}/src/lib.rt"))?;
    fs::create_dir_all(dest.join("src")).map_err(|e| e.to_string())?;
    fs::write(dest.join("Rutter.toml"), manifest_text).map_err(|e| e.to_string())?;
    fs::write(dest.join("src/lib.rt"), lib_text).map_err(|e| e.to_string())?;
    // Optional extra .rt files listed in index.txt (best-effort).
    if let Ok(index) = fetch_text(&format!("{base}/{name}/{version}/src/index.txt")) {
        for line in index.lines() {
            let file = line.trim();
            if file.is_empty() || file == "lib.rt" || !file.ends_with(".rt") {
                continue;
            }
            if file.contains('/') || file.contains('\\') || file.contains("..") {
                continue;
            }
            if let Ok(text) = fetch_text(&format!("{base}/{name}/{version}/src/{file}")) {
                let _ = fs::write(dest.join("src").join(file), text);
            }
        }
    }
    Ok(dest)
}

pub fn dependency_root(root: &Path, name: &str, spec: &str) -> Result<PathBuf, String> {
    if let Some(version) = spec.strip_prefix("registry:") {
        if !valid_name(name) || !valid_version(version) {
            return Err("Invalid registry package".into());
        }
        let base = configured_registry()?;
        if is_remote_registry(&base) {
            return download_remote_package(&base, name, version);
        }
        return Ok(registry_root()?.join(name).join(version));
    }
    Ok(root.join(spec))
}

fn quoted(s: &str) -> Result<String, String> {
    let s = s.trim();
    let value = s
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or("Expected a double-quoted string")?;
    if value.contains(['"', '\\', '\n', '\r']) {
        return Err("Invalid string".into());
    }
    Ok(value.into())
}

pub fn manifest(root: &Path) -> Result<Manifest, String> {
    let path = root.join("Rutter.toml");
    let contents = fs::read_to_string(&path).map_err(|e| format!("{}: {}", path.display(), e))?;
    let mut section = "";
    let mut name = None;
    let mut version = None;
    let mut target = None;
    let mut dependencies = BTreeMap::new();
    for (i, line) in contents.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "[package]" {
            section = "package";
            continue;
        }
        if line == "[dependencies]" {
            section = "dependencies";
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("{}:{}: Expected '='", path.display(), i + 1))?;
        let key = key.trim();
        let value = quoted(value).map_err(|e| format!("{}:{}: {}", path.display(), i + 1, e))?;
        match (section, key) {
            ("package", "name") if name.is_none() => name = Some(value),
            ("package", "version") if version.is_none() => version = Some(value),
            ("package", "target") if target.is_none() && value == "browser" => target = Some(value),
            ("dependencies", _) if valid_name(key) => {
                if dependencies.insert(key.into(), value).is_some() {
                    return Err(format!("Duplicate dependency: {}", key));
                }
            }
            _ => {
                return Err(format!(
                    "{}:{}: Unknown or duplicate field",
                    path.display(),
                    i + 1
                ))
            }
        }
    }
    let name = name
        .filter(|s| valid_name(s))
        .ok_or("A valid package name is required")?;
    let version = version
        .filter(|s| valid_version(s))
        .ok_or("Version must use x.y.z format")?;
    Ok(Manifest {
        name,
        version,
        target,
        dependencies,
    })
}

fn serialize(m: &Manifest) -> String {
    let mut out = format!(
        "[package]\nname = \"{}\"\nversion = \"{}\"\n",
        m.name, m.version
    );
    if let Some(target) = &m.target {
        out.push_str(&format!("target = \"{}\"\n", target));
    }
    out.push_str("\n[dependencies]\n");
    for (name, path) in &m.dependencies {
        out.push_str(&format!("{} = \"{}\"\n", name, path));
    }
    out
}

pub fn init(root: &Path) -> Result<(), String> {
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| valid_name(s))
        .ok_or("Directory name must contain only letters, digits, and underscores, and start with a letter or underscore")?;
    if root.join("Rutter.toml").exists() || root.join("src/main.rt").exists() {
        return Err("Project files already exist".into());
    }
    fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    let m = Manifest {
        name: name.into(),
        version: "0.1.0".into(),
        target: None,
        dependencies: BTreeMap::new(),
    };
    fs::write(
        root.join("src/main.rt"),
        "fn main():\n    print(\"Hello, Rutter!\")\n",
    )
    .map_err(|e| e.to_string())?;
    fs::write(root.join("Rutter.toml"), serialize(&m)).map_err(|e| e.to_string())
}

/// Return all valid versions of a package in ascending numeric order.
pub fn versions(name: &str) -> Result<Vec<String>, String> {
    if !valid_name(name) {
        return Err("Invalid package name".into());
    }
    let base = configured_registry()?;
    if is_remote_registry(&base) {
        let base = base.trim_end_matches('/');
        let index = fetch_text(&format!("{base}/{name}/versions.txt"))
            .or_else(|_| fetch_text(&format!("{base}/{name}/index.txt")))?;
        let mut versions: Vec<((u64, u64, u64), String)> = index
            .lines()
            .filter_map(|line| {
                let version = line.trim();
                version_key(version).map(|key| (key, version.to_string()))
            })
            .collect();
        versions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        versions.dedup_by(|a, b| a.1 == b.1);
        if versions.is_empty() {
            return Err(format!("No valid version found in registry: {}", name));
        }
        return Ok(versions.into_iter().map(|(_, version)| version).collect());
    }
    let directory = registry_root()?.join(name);
    let entries = fs::read_dir(&directory)
        .map_err(|_| format!("Package not found in the local registry: {}", name))?;
    let mut versions: Vec<((u64, u64, u64), String)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let version = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = version_key(&version) else {
            continue;
        };
        if !entry.path().join("src/lib.rt").is_file() {
            continue;
        }
        let Ok(m) = manifest(&entry.path()) else {
            continue;
        };
        if m.name != name || m.version != version {
            continue;
        }
        versions.push((key, version));
    }
    versions.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    versions.dedup_by(|a, b| a.1 == b.1);
    if versions.is_empty() {
        return Err(format!(
            "No valid version found in the local registry: {}",
            name
        ));
    }
    Ok(versions.into_iter().map(|(_, version)| version).collect())
}

fn latest_version(name: &str) -> Result<String, String> {
    versions(name)?
        .pop()
        .ok_or_else(|| format!("No valid version found in registry: {}", name))
}

/// Install a named package from the local registry, pinning its latest version.
pub fn install(root: &Path, dependency: &str) -> Result<(), String> {
    if valid_name(dependency) {
        let version = latest_version(dependency)?;
        add(root, &format!("{}@{}", dependency, version))
    } else {
        add(root, dependency)
    }
}

pub fn add(root: &Path, dependency: &str) -> Result<(), String> {
    if valid_name(dependency) && !root.join(dependency).is_dir() {
        return install(root, dependency);
    }
    if let Some((name, version)) = dependency.split_once('@') {
        if !valid_name(name) || !valid_version(version) {
            return Err("A package name and x.y.z version are required".into());
        }
        let mut m = manifest(root)?;
        if m.name == name || m.dependencies.contains_key(name) {
            return Err("Package already exists or depends on itself".into());
        }
        let spec = format!("registry:{}", version);
        let dep = dependency_root(root, name, &spec)?;
        let dm = manifest(&dep)?;
        if dm.name != name || dm.version != version || !dep.join("src/lib.rt").is_file() {
            return Err("Registry package does not match its manifest".into());
        }
        let mut seen = HashSet::new();
        visit_lock(&dep, &mut HashSet::new(), &mut seen, &mut Vec::new())?;
        if seen.contains(&root.canonicalize().map_err(|e| e.to_string())?) {
            return Err("Dependency cycle".into());
        }
        m.dependencies.insert(name.into(), spec);
        return fs::write(root.join("Rutter.toml"), serialize(&m)).map_err(|e| e.to_string());
    }
    let mut m = manifest(root)?;
    let path = root.join(dependency);
    let dep = manifest(&path)?;
    if dep.name == m.name {
        return Err("A package cannot depend on itself".into());
    }
    if !path.join("src/lib.rt").is_file() {
        return Err("Dependency requires src/lib.rt".into());
    }
    let mut seen = HashSet::new();
    visit_lock(&path, &mut HashSet::new(), &mut seen, &mut Vec::new())?;
    if seen.contains(&root.canonicalize().map_err(|e| e.to_string())?) {
        return Err("This would create a dependency cycle".into());
    }
    if m.dependencies.contains_key(&dep.name) {
        return Err("Dependency already exists".into());
    }
    let normalized = dependency.replace('\\', "/");
    if normalized.contains(['"', '#', '\n', '\r']) {
        return Err("Invalid dependency path".into());
    }
    m.dependencies.insert(dep.name, normalized);
    fs::write(root.join("Rutter.toml"), serialize(&m)).map_err(|e| e.to_string())
}

/// Update pinned registry dependencies to their latest published versions.
///
/// Returns `(name, previous_version, new_version)` for each changed dependency.
/// Local path dependencies are left untouched. The manifest and lockfile are
/// restored if writing the updated lockfile fails.
pub fn update(root: &Path) -> Result<Vec<(String, String, String)>, String> {
    let mut m = manifest(root)?;
    let mut updates = Vec::new();
    for (name, spec) in m.dependencies.iter_mut() {
        let Some(current) = spec.strip_prefix("registry:") else {
            continue;
        };
        let Some(current_key) = version_key(current) else {
            continue;
        };
        let latest = latest_version(name)?;
        let Some(latest_key) = version_key(&latest) else {
            continue;
        };
        if latest_key <= current_key {
            continue;
        }
        let new_spec = format!("registry:{}", latest);
        let dep = dependency_root(root, name, &new_spec)?;
        let dm = manifest(&dep)?;
        if dm.name != *name || dm.version != latest || !dep.join("src/lib.rt").is_file() {
            return Err(format!(
                "Registry package does not match its manifest: {}",
                name
            ));
        }
        updates.push((name.clone(), current.to_string(), latest.clone()));
        *spec = new_spec;
    }
    if updates.is_empty() {
        lock(root)?;
        return Ok(updates);
    }
    let manifest_path = root.join("Rutter.toml");
    let lock_path = root.join("Rutter.lock");
    let old_manifest = fs::read(&manifest_path).map_err(|e| e.to_string())?;
    let old_lock = fs::read(&lock_path).ok();
    fs::write(&manifest_path, serialize(&m)).map_err(|e| e.to_string())?;
    if let Err(err) = lock(root) {
        let _ = fs::write(&manifest_path, old_manifest);
        match old_lock {
            Some(bytes) => {
                let _ = fs::write(&lock_path, bytes);
            }
            None => {
                let _ = fs::remove_file(&lock_path);
            }
        }
        return Err(err);
    }
    Ok(updates)
}

/// Remove a direct dependency from the project manifest.
pub fn remove(root: &Path, dependency: &str) -> Result<(), String> {
    let mut m = manifest(root)?;
    if m.dependencies.remove(dependency).is_none() {
        return Err(format!("Dependency not found: {}", dependency));
    }
    fs::write(root.join("Rutter.toml"), serialize(&m)).map_err(|e| e.to_string())
}

/// Return the project's direct dependencies as `(name, spec)` in name order.
pub fn dependencies(root: &Path) -> Result<Vec<(String, String)>, String> {
    Ok(manifest(root)?.dependencies.into_iter().collect())
}

fn copy_sources(src: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err("Symbolic links cannot be published".into());
        }
        let target = dest.join(entry.file_name());
        if kind.is_dir() {
            copy_sources(&entry.path(), &target)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|e| e == "rt") {
            fs::copy(entry.path(), target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn publish(root: &Path) -> Result<(), String> {
    let m = manifest(root)?;
    if !root.join("src/lib.rt").is_file() {
        return Err("src/lib.rt is required".into());
    }
    if m.dependencies.values().any(|s| !s.starts_with("registry:")) {
        return Err("Published packages must use registry versions for dependencies".into());
    }
    visit_lock(
        root,
        &mut HashSet::new(),
        &mut HashSet::new(),
        &mut Vec::new(),
    )?;
    let registry = registry_root()?;
    fs::create_dir_all(&registry).map_err(|e| e.to_string())?;
    if registry
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root.join("src").canonicalize().map_err(|e| e.to_string())?)
    {
        return Err("Registry directory cannot be inside the source directory".into());
    }
    let dest = registry.join(&m.name).join(&m.version);
    if dest.exists() {
        return Err("This package version is already published".into());
    }
    fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    copy_sources(&root.join("src"), &dest.join("src"))?;
    fs::write(dest.join("Rutter.toml"), serialize(&m)).map_err(|e| e.to_string())
}

fn visit_lock(
    root: &Path,
    active: &mut HashSet<PathBuf>,
    seen: &mut HashSet<PathBuf>,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    let canonical = root.canonicalize().map_err(|e| e.to_string())?;
    if active.contains(&canonical) {
        return Err(format!("Dependency cycle: {}", root.display()));
    }
    if seen.contains(&canonical) {
        return Ok(());
    }
    active.insert(canonical.clone());
    let m = manifest(root)?;
    for (alias, path) in &m.dependencies {
        let dep = dependency_root(root, alias, path)?;
        let dm = manifest(&dep)?;
        if &dm.name != alias {
            return Err(format!("Package name mismatch: {} / {}", alias, dm.name));
        }
        if let Some(version) = path.strip_prefix("registry:") {
            if dm.version != version {
                return Err(format!("Package version mismatch: {}", alias));
            }
        }
        visit_lock(&dep, active, seen, lines)?;
        lines.push(format!(
            "[[dependency]]\nfrom = \"{}\"\nname = \"{}\"\nversion = \"{}\"\npath = \"{}\"\n",
            m.name, dm.name, dm.version, path
        ));
    }
    active.remove(&canonical);
    seen.insert(canonical);
    Ok(())
}

pub fn lock(root: &Path) -> Result<(), String> {
    let mut lines = Vec::new();
    visit_lock(root, &mut HashSet::new(), &mut HashSet::new(), &mut lines)?;
    lines.sort();
    lines.dedup();
    fs::write(
        root.join("Rutter.lock"),
        format!("# Local package resolution lock\n{}\n", lines.join("\n")),
    )
    .map_err(|e| e.to_string())
}
