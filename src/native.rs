//! Standalone executable packaging.
//!
//! Rutter executables are the current VM runtime with compiled bytecode
//! appended. Building never invokes an external compiler.
use crate::compile::Compiled;
use std::fs;
use std::path::{Path, PathBuf};

fn fingerprint(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

pub fn build(
    compiled: &Compiled,
    source: &str,
    output: Option<&str>,
    overwrite: bool,
    opt_level: u8,
) -> Result<PathBuf, String> {
    let output = output.map(PathBuf::from).unwrap_or_else(|| {
        let path = Path::new(source).with_extension(std::env::consts::EXE_EXTENSION);
        if path == Path::new(source) {
            path.with_extension("out")
        } else {
            path
        }
    });
    if output.exists() && !overwrite {
        return Err(format!("Output already exists: {}", output.display()));
    }
    let executable = std::env::current_exe()
        .map_err(|e| format!("Could not locate current executable: {}", e))?;
    let payload = crate::bundle::encode(compiled);
    // Project builds reuse the executable when program, runtime and options match.
    let cache = if overwrite {
        let runtime = fs::read(&executable)
            .map_err(|e| format!("Could not read current executable: {}", e))?;
        let mut inputs = payload.clone();
        inputs.extend_from_slice(&runtime);
        inputs.extend_from_slice(b"rutter-bundle-v1");
        inputs.push(opt_level);
        let key = fingerprint(&inputs);
        let stamp = output.with_extension("rutter-stamp");
        if let (Ok(saved), Ok(binary)) = (fs::read_to_string(&stamp), fs::read(&output)) {
            if saved == format!("{}:{}", key, fingerprint(&binary)) {
                println!("Cached: {}", output.display());
                return Ok(output);
            }
        }
        Some((stamp, key))
    } else {
        None
    };
    crate::bundle::write_executable(&executable, compiled, &output)?;
    if let Some((stamp, key)) = cache {
        let binary = fs::read(&output).map_err(|e| e.to_string())?;
        fs::write(stamp, format!("{}:{}", key, fingerprint(&binary))).map_err(|e| e.to_string())?;
    }
    Ok(output)
}
