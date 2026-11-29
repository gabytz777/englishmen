//! Project dependencies: `em add`, `em remove` and `em install`.
//!
//! Dependencies live in the `[dependencies]` section of `englishmen.emc` and
//! their values are local paths or git URLs. Installing resolves each one
//! into `packages/<name>`, then writes `englishmen.lock` with a `[metadata]`
//! section and a `[packages]` section mapping each name to `"version|checksum"`
//! (lowercase SHA-256 hex over the whole package directory).
//!
//! There is deliberately no registry: everything is resolved from files in
//! the project or from the explicitly named git source.

use crate::config::{default_emc, EmConfig};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const MANIFEST_FILE: &str = "englishmen.emc";
pub const LOCK_FILE: &str = "englishmen.lock";
pub const PACKAGES_DIR: &str = "packages";
pub const DEPENDENCIES_SECTION: &str = "dependencies";
pub const LOCK_METADATA_SECTION: &str = "metadata";
pub const LOCK_PACKAGES_SECTION: &str = "packages";
pub const LOCK_VERSION: &str = "1";

/// One entry written to `englishmen.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockEntry {
    pub version: String,
    pub checksum: String,
}

/// A dependency name and the value stored for it in `englishmen.emc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub name: String,
    pub value: String,
}

/// Read the `[dependencies]` section of a project manifest.
pub fn dependencies(config: &EmConfig) -> BTreeMap<String, String> {
    config
        .sections
        .get(DEPENDENCIES_SECTION)
        .cloned()
        .unwrap_or_default()
}

/// Split `em add` arguments into a package name and an optional source.
///
/// `em add foo` adds the local package `packages/foo`. `em add <path-or-url>`
/// uses the last path component as the name; `em add foo <source>` names the
/// package explicitly.
pub fn split_add_args(args: &[String]) -> Result<(String, Option<String>), String> {
    match args.len() {
        1 => {
            let arg = &args[0];
            if is_source(arg) {
                Ok((package_name_from_source(arg)?, Some(arg.clone())))
            } else {
                validate_name(arg)?;
                Ok((arg.clone(), None))
            }
        }
        2 => {
            validate_name(&args[0])?;
            Ok((args[0].clone(), Some(args[1].clone())))
        }
        _ => Err("'em add' expects a package name, or a name and a source".to_string()),
    }
}

/// Add (or update) a dependency in `englishmen.emc`.
///
/// The stored value is always a path or git URL. With no explicit source it
/// defaults to `packages/<name>`; paths are copied into `packages/` and git
/// URLs are cloned there at install time.
pub fn add(project_dir: &Path, name: &str, source: Option<&str>) -> Result<Dependency, String> {
    validate_name(name)?;
    let value = match source {
        Some(source) => source.trim().to_string(),
        None => format!("{PACKAGES_DIR}/{name}"),
    };
    if !is_url(&value) && !is_path(&value) {
        return Err(format!(
            "'{value}' is not a path or a git URL; use a local package path or a git URL"
        ));
    }
    edit_dependency(project_dir, name, Some(&value))?;
    Ok(Dependency {
        name: name.to_string(),
        value,
    })
}

/// Remove a dependency from `englishmen.emc` without deleting its files.
pub fn remove(project_dir: &Path, name: &str) -> Result<(), String> {
    validate_name(name)?;
    edit_dependency(project_dir, name, None)
}

/// Resolve every (or the named) dependency and rewrite `englishmen.lock`.
pub fn install(project_dir: &Path, only: &[String]) -> Result<BTreeMap<String, LockEntry>, String> {
    let manifest = project_dir.join(MANIFEST_FILE);
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("Could not read '{}': {e}", manifest.display()))?;
    let config = EmConfig::parse(&text);
    let deps = dependencies(&config);

    for name in only {
        if !deps.contains_key(name) {
            return Err(format!(
                "Dependency '{name}' is not listed in {MANIFEST_FILE}"
            ));
        }
    }

    let selected: BTreeMap<&String, &String> = deps
        .iter()
        .filter(|(name, _)| only.is_empty() || only.iter().any(|wanted| wanted == *name))
        .collect();

    if !selected.is_empty() {
        std::fs::create_dir_all(project_dir.join(PACKAGES_DIR))
            .map_err(|e| format!("Could not create {PACKAGES_DIR}/: {e}"))?;
    }

    let mut installed = BTreeMap::new();
    for (name, value) in selected {
        let package_dir = resolve_package(project_dir, name, value)?;
        let version = package_version(&package_dir)?.unwrap_or_else(|| "0.0.0".to_string());
        installed.insert(
            name.clone(),
            LockEntry {
                version,
                checksum: checksum_dir(&package_dir)?,
            },
        );
    }

    write_lock(project_dir, &installed)?;
    Ok(installed)
}

/// Write the deterministic lock file. Equal dependency sets always produce
/// byte-for-byte equal output.
pub fn write_lock(
    project_dir: &Path,
    installed: &BTreeMap<String, LockEntry>,
) -> Result<(), String> {
    let mut out = format!(
        "[{LOCK_METADATA_SECTION}]\nlockVersion = {}\n\n[{LOCK_PACKAGES_SECTION}]\n",
        quote(LOCK_VERSION)
    );
    for (name, entry) in installed {
        out.push_str(&format!(
            "{name} = {}\n",
            quote(&format!("{}|{}", entry.version, entry.checksum))
        ));
    }
    let path = project_dir.join(LOCK_FILE);
    std::fs::write(&path, out).map_err(|e| format!("Could not write '{}': {e}", path.display()))
}

/// Read `englishmen.lock` into its `[packages]` entries.
#[allow(dead_code)]
pub fn read_lock(project_dir: &Path) -> Result<BTreeMap<String, LockEntry>, String> {
    let path = project_dir.join(LOCK_FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Could not read '{}': {e}", path.display()))?;
    let config = EmConfig::parse(&text);
    let mut entries = BTreeMap::new();
    if let Some(section) = config.sections.get(LOCK_PACKAGES_SECTION) {
        for (name, value) in section {
            let (version, checksum) = value
                .split_once('|')
                .ok_or_else(|| format!("Lock entry '{name}' is not 'version|checksum'"))?;
            entries.insert(
                name.clone(),
                LockEntry {
                    version: version.to_string(),
                    checksum: checksum.to_string(),
                },
            );
        }
    }
    Ok(entries)
}

/// SHA-256 as lowercase hex. Implemented here so the package manager works
/// offline without adding a dependency to `Cargo.toml`.
#[allow(dead_code)]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize_hex()
}

/// Checksum a package directory. The canonical stream is all regular files
/// recursively, sorted by their `/`-separated relative path bytes; for each
/// file it feeds `path + NUL + decimal byte length + LF + raw bytes` into
/// SHA-256. This makes the digest independent of filesystem iteration order.
pub fn checksum_dir(dir: &Path) -> Result<String, String> {
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files)?;
    files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut hasher = Sha256::new();
    for (key, path) in &files {
        hasher.update(key.as_bytes());
        hasher.update(&[0]);
        let bytes =
            std::fs::read(path).map_err(|e| format!("Could not read '{}': {e}", path.display()))?;
        hasher.update(bytes.len().to_string().as_bytes());
        hasher.update(&[b'\n']);
        hasher.update(&bytes);
    }
    Ok(hasher.finalize_hex())
}

// ---------------------------------------------------------------------------
// Manifest editing
// ---------------------------------------------------------------------------

/// Insert, replace or remove `name` in the `[dependencies]` section while
/// leaving the rest of the manifest (including comments) untouched.
fn edit_dependency(project_dir: &Path, name: &str, value: Option<&str>) -> Result<(), String> {
    let path = project_dir.join(MANIFEST_FILE);
    let text = if path.exists() {
        std::fs::read_to_string(&path)
            .map_err(|e| format!("Could not read '{}': {e}", path.display()))?
    } else {
        default_emc(
            project_dir
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Project".to_string())
                .as_str(),
        )
    };

    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let section = format!("[{DEPENDENCIES_SECTION}]");
    let start = lines
        .iter()
        .position(|line| line.trim() == section)
        .ok_or_else(|| {
            if value.is_none() {
                format!("Dependency '{name}' is not listed in {MANIFEST_FILE}")
            } else {
                format!("No [{DEPENDENCIES_SECTION}] section in {MANIFEST_FILE}")
            }
        });

    let result = if let Ok(start) = start {
        let mut end = start + 1;
        while end < lines.len() && !is_section_header(&lines[end]) {
            end += 1;
        }
        let mut section_lines = lines[start + 1..end].to_vec();
        let mut found = false;
        let mut kept = Vec::new();
        for line in &section_lines {
            if key_of(line).as_deref() == Some(name) {
                if !found {
                    found = true;
                    if let Some(value) = value {
                        kept.push(format!("{name} = {}", quote(value)));
                    }
                }
            } else {
                kept.push(line.clone());
            }
        }
        section_lines = kept;
        if let Some(value) = value {
            if !found {
                section_lines.push(format!("{name} = {}", quote(value)));
            }
        } else if !found {
            return Err(format!(
                "Dependency '{name}' is not listed in {MANIFEST_FILE}"
            ));
        }

        let mut result = Vec::new();
        result.extend_from_slice(&lines[..start + 1]);
        result.extend(section_lines);
        result.extend_from_slice(&lines[end..]);
        result
    } else if let Some(value) = value {
        let mut result = lines;
        while result.last().is_some_and(|line| line.trim().is_empty()) {
            result.pop();
        }
        if !result.is_empty() {
            result.push(String::new());
        }
        result.push(section);
        result.push(format!("{name} = {}", quote(value)));
        result
    } else {
        return Err(format!(
            "Dependency '{name}' is not listed in {MANIFEST_FILE}"
        ));
    };

    let mut output = result.join("\n");
    output.push('\n');
    std::fs::write(&path, output).map_err(|e| format!("Could not write '{}': {e}", path.display()))
}

fn is_section_header(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('[') && line.ends_with(']') && line.len() > 2
}

fn key_of(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
        return None;
    }
    trimmed
        .split_once('=')
        .map(|(key, _)| key.trim().to_string())
}

fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

fn validate_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(())
    } else {
        Err(format!(
            "Invalid package name '{name}' (use letters, digits, '_', '-' and '.')"
        ))
    }
}

fn is_url(value: &str) -> bool {
    value.contains("://") || value.starts_with("git@") || value.ends_with(".git")
}

fn is_path(value: &str) -> bool {
    value.starts_with('.') || value.contains('/') || value.contains('\\') || value.starts_with('/')
}

fn is_source(value: &str) -> bool {
    is_url(value) || is_path(value)
}

fn package_name_from_source(source: &str) -> Result<String, String> {
    let trimmed = source.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    let last = trimmed
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(trimmed);
    let name: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    validate_name(&name)?;
    Ok(name)
}

fn package_version(dir: &Path) -> Result<Option<String>, String> {
    let path = dir.join(MANIFEST_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("Could not read '{}': {e}", path.display()))?;
    let version = EmConfig::parse(&text)
        .get("version")
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    Ok(version)
}

fn resolve_package(project_dir: &Path, name: &str, value: &str) -> Result<PathBuf, String> {
    let target = project_dir.join(PACKAGES_DIR).join(name);
    if is_url(value) {
        if !target.exists() {
            let status = Command::new("git")
                .arg("clone")
                .arg("--quiet")
                .arg(value)
                .arg(&target)
                .status()
                .map_err(|e| format!("Could not run git to fetch '{value}': {e}"))?;
            if !status.success() {
                return Err(format!(
                    "Could not fetch '{value}' into {}/{name}. Englishmen does not use a registry: point at a local clone or path to work offline.",
                    PACKAGES_DIR
                ));
            }
        }
        return Ok(target);
    }

    let source = project_dir.join(value);
    if !source.exists() {
        return Err(format!(
            "Package source '{}' does not exist",
            source.display()
        ));
    }
    if same_path(&source, &target) {
        return Ok(target);
    }
    if target.exists() {
        std::fs::remove_dir_all(&target)
            .map_err(|e| format!("Could not replace '{}': {e}", target.display()))?;
    }
    copy_dir(&source, &target)?;
    Ok(target)
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn copy_dir(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target)
        .map_err(|e| format!("Could not create '{}': {e}", target.display()))?;
    let entries = std::fs::read_dir(source)
        .map_err(|e| format!("Could not list '{}': {e}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read directory entry: {e}"))?;
        let name = entry.file_name();
        let from = entry.path();
        let to = target.join(&name);
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Could not inspect '{}': {e}", from.display()))?;
        if file_type.is_dir() {
            copy_dir(&from, &to)?;
        } else if file_type.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|e| format!("Could not copy '{}': {e}", from.display()))?;
        }
    }
    Ok(())
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("Could not list '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read directory entry: {e}"))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Could not inspect '{}': {e}", path.display()))?;
        if file_type.is_dir() {
            collect_files(root, &path, out)?;
        } else if file_type.is_file() {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let key = relative
                .components()
                .filter_map(|c| match c {
                    Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            out.push((key, path));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Small, dependency-free SHA-256
// ---------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buffer: Vec<u8>,
    len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Sha256 {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: Vec::with_capacity(64),
            len: 0,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        self.len = self.len.wrapping_add(bytes.len() as u64);
        for byte in bytes {
            self.buffer.push(*byte);
            if self.buffer.len() == 64 {
                let block: [u8; 64] = self.buffer[..].try_into().unwrap();
                self.compress(&block);
                self.buffer.clear();
            }
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.len.wrapping_mul(8);
        self.buffer.push(0x80);
        while self.buffer.len() % 64 != 56 {
            self.buffer.push(0);
        }
        self.buffer.extend_from_slice(&bit_len.to_be_bytes());
        let mut digest = [0u8; 32];
        while !self.buffer.is_empty() {
            let block: [u8; 64] = self.buffer[..64].try_into().unwrap();
            self.compress(&block);
            self.buffer.drain(..64);
        }
        for (i, word) in self.state.iter().enumerate() {
            digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    fn finalize_hex(self) -> String {
        self.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("em_packages_unit_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_package(dir: &Path, name: &str, version: &str, files: &[(&str, &str)]) -> PathBuf {
        let package = dir.join(PACKAGES_DIR).join(name);
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join(MANIFEST_FILE),
            format!("name = \"{name}\"\nversion = \"{version}\"\nmain = \"main.enm\"\n"),
        )
        .unwrap();
        for (path, contents) in files {
            let path = package.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }
        package
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"hello world"),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
        let long = "a".repeat(1000);
        assert_eq!(
            sha256_hex(long.as_bytes()),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn directory_checksum_uses_the_canonical_stream() {
        let dir = scratch("canonical_stream");
        let package = make_package(&dir, "stream", "1.0.0", &[("main.enm", "say(1)\n")]);
        let mut stream = Vec::new();
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            (
                "englishmen.emc".to_string(),
                std::fs::read(package.join(MANIFEST_FILE)).unwrap(),
            ),
            ("main.enm".to_string(), b"say(1)\n".to_vec()),
        ];
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (name, bytes) in entries {
            stream.extend_from_slice(name.as_bytes());
            stream.push(0);
            stream.extend_from_slice(bytes.len().to_string().as_bytes());
            stream.push(b'\n');
            stream.extend_from_slice(&bytes);
        }
        assert_eq!(checksum_dir(&package).unwrap(), sha256_hex(&stream));
    }

    #[test]
    fn checksums_are_stable_and_sensitive_to_contents_and_paths() {
        let dir = scratch("checksum");
        let package = make_package(&dir, "a", "1.0.0", &[("main.enm", "say(1)\n")]);
        let first = checksum_dir(&package).unwrap();
        assert_eq!(first, checksum_dir(&package).unwrap());

        // The same files in another directory hash identically: the digest
        // uses paths relative to the package root.
        let copy = dir.join("copy_of_a");
        copy_dir(&package, &copy).unwrap();
        assert_eq!(first, checksum_dir(&copy).unwrap());
        std::fs::write(copy.join("main.enm"), "say(2)\n").unwrap();
        assert_ne!(first, checksum_dir(&copy).unwrap());

        let renamed = dir.join("renamed_file");
        std::fs::create_dir_all(&renamed).unwrap();
        copy_dir(&package, &renamed).unwrap();
        std::fs::rename(renamed.join("main.enm"), renamed.join("other.enm")).unwrap();
        assert_ne!(first, checksum_dir(&renamed).unwrap());
    }

    #[test]
    fn add_and_remove_edit_only_the_dependencies_section() {
        let dir = scratch("edit");
        std::fs::write(
            dir.join(MANIFEST_FILE),
            "# keep me\nname = \"Demo\"\n\n[other]\nk = \"v\"\n",
        )
        .unwrap();
        make_package(&dir, "hello", "2.3.4", &[]);

        let dep = add(&dir, "hello", None).unwrap();
        assert_eq!(dep.value, "packages/hello");
        let text = std::fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        assert!(text.starts_with("# keep me\nname = \"Demo\""));
        assert!(text.contains("[other]\nk = \"v\"\n"));
        assert!(text.contains("[dependencies]\nhello = \"packages/hello\"\n"));

        let config = EmConfig::parse(&text);
        assert_eq!(
            dependencies(&config).get("hello").map(String::as_str),
            Some("packages/hello")
        );

        add(&dir, "hello", Some("./vendor/hello")).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join(MANIFEST_FILE))
                .unwrap()
                .matches("hello = ")
                .count(),
            1
        );

        remove(&dir, "hello").unwrap();
        assert!(!std::fs::read_to_string(dir.join(MANIFEST_FILE))
            .unwrap()
            .contains("hello"));
        assert!(remove(&dir, "hello").is_err());
    }

    #[test]
    fn add_accepts_a_git_url_and_derives_its_name() {
        let (name, source) =
            split_add_args(&["https://example.test/team/widget.git".to_string()]).unwrap();
        assert_eq!(name, "widget");
        assert_eq!(
            source.as_deref(),
            Some("https://example.test/team/widget.git")
        );

        let dir = scratch("url");
        std::fs::write(dir.join(MANIFEST_FILE), "name = \"Demo\"\n").unwrap();
        let dep = add(&dir, &name, source.as_deref()).unwrap();
        assert_eq!(dep.value, "https://example.test/team/widget.git");
    }

    #[test]
    fn install_writes_sorted_versions_and_checksums() {
        let dir = scratch("install");
        std::fs::write(
            dir.join(MANIFEST_FILE),
            "name = \"Demo\"\nmain = \"main.enm\"\n",
        )
        .unwrap();
        let zeta = make_package(&dir, "zeta", "1.2.3", &[("main.enm", "say(\"z\")\n")]);
        let alpha = make_package(&dir, "alpha", "0.1.0", &[("main.enm", "say(\"a\")\n")]);
        add(&dir, "zeta", None).unwrap();
        add(&dir, "alpha", None).unwrap();

        let installed = install(&dir, &[]).unwrap();
        assert_eq!(installed.len(), 2);
        let names: Vec<_> = installed.keys().map(String::as_str).collect();
        assert_eq!(names, vec!["alpha", "zeta"]);
        assert_eq!(installed["alpha"].version, "0.1.0");
        assert_eq!(installed["zeta"].version, "1.2.3");
        assert_eq!(installed["alpha"].checksum, checksum_dir(&alpha).unwrap());
        assert_eq!(installed["zeta"].checksum, checksum_dir(&zeta).unwrap());

        let lock = read_lock(&dir).unwrap();
        assert_eq!(lock, installed);
        let text = std::fs::read_to_string(dir.join(LOCK_FILE)).unwrap();
        assert_eq!(
            text,
            format!(
                "[metadata]\nlockVersion = \"1\"\n\n[packages]\nalpha = \"0.1.0|{}\"\nzeta = \"1.2.3|{}\"\n",
                installed["alpha"].checksum, installed["zeta"].checksum
            )
        );
        assert!(text.find("alpha = ").unwrap() < text.find("zeta = ").unwrap());

        let again = install(&dir, &[]).unwrap();
        assert_eq!(again, installed);
        assert_eq!(std::fs::read_to_string(dir.join(LOCK_FILE)).unwrap(), text);
    }

    #[test]
    fn install_rejects_a_missing_source_and_an_unknown_name() {
        let dir = scratch("errors");
        std::fs::write(dir.join(MANIFEST_FILE), "name = \"Demo\"\n").unwrap();
        add(&dir, "missing", Some("./not-here")).unwrap();
        let err = install(&dir, &[]).unwrap_err();
        assert!(err.contains("does not exist"));

        let err = install(&dir, &["unknown".to_string()]).unwrap_err();
        assert!(err.contains("is not listed"));
    }

    #[test]
    fn install_copies_a_local_directory_source() {
        let dir = scratch("local_source");
        std::fs::write(dir.join(MANIFEST_FILE), "name = \"Demo\"\n").unwrap();
        let source = dir.join("vendor");
        std::fs::create_dir_all(source.join("src")).unwrap();
        std::fs::write(
            source.join(MANIFEST_FILE),
            "name = \"gadget\"\nversion = \"4.5.6\"\n",
        )
        .unwrap();
        std::fs::write(source.join("src/main.enm"), "say(\"gadget\")\n").unwrap();

        add(&dir, "gadget", Some("./vendor")).unwrap();
        let installed = install(&dir, &[]).unwrap();
        assert_eq!(installed["gadget"].version, "4.5.6");
        assert!(dir.join(PACKAGES_DIR).join("gadget/src/main.enm").exists());
        assert_eq!(
            installed["gadget"].checksum,
            checksum_dir(&dir.join(PACKAGES_DIR).join("gadget")).unwrap()
        );
    }
}
