//! Rutter package manifests and local registry management.
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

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

fn registry_root() -> Result<PathBuf, String> {
    let home = std::env::var_os("RUTTER_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|p| PathBuf::from(p).join(".rutter"))
        })
        .ok_or("RUTTER_HOME or a user home directory is required")?;
    Ok(home.join("registry"))
}

pub fn dependency_root(root: &Path, name: &str, spec: &str) -> Result<PathBuf, String> {
    if let Some(version) = spec.strip_prefix("registry:") {
        if !valid_name(name) || !valid_version(version) {
            return Err("Invalid registry package".into());
        }
        Ok(registry_root()?.join(name).join(version))
    } else {
        Ok(root.join(spec))
    }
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

fn latest_version(name: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err("Invalid package name".into());
    }
    let directory = registry_root()?.join(name);
    let entries = fs::read_dir(&directory)
        .map_err(|_| format!("Package not found in the local registry: {}", name))?;
    let mut versions = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let version = entry.file_name().to_string_lossy().into_owned();
        if !valid_version(&version) || !entry.path().join("src/lib.rt").is_file() {
            continue;
        }
        let Ok(m) = manifest(&entry.path()) else {
            continue;
        };
        if m.name != name || m.version != version {
            continue;
        }
        let numbers: Option<Vec<u64>> = version.split('.').map(|p| p.parse().ok()).collect();
        if let Some(numbers) = numbers {
            versions.push((numbers, version));
        }
    }
    versions
        .into_iter()
        .max()
        .map(|(_, version)| version)
        .ok_or_else(|| format!("No valid version found in the local registry: {}", name))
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
