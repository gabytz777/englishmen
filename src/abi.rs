//! Stable C ABI for native modules.
//!
//! This module is the Rust mirror of `bootstrap-c/abi.h`.  The C bootstrap
//! runtime and the Rust core must agree on the same version numbers, module
//! contract and negotiation rules so that an image produced for one host runs
//! unchanged on the other.  Nothing here adds language syntax: the ABI only
//! formalises the native `host` module that images access through `import host`.
//!
//! The exported C entry points and their Rust counterparts are:
//!
//! | C (`abi.h` / `host.c`)              | Rust                          |
//! |-------------------------------------|-------------------------------|
//! | `EM_ABI_VERSION`                    | [`EM_ABI_VERSION`]            |
//! | `EM_ABI_MIN_VERSION`                | [`EM_ABI_MIN_VERSION`]        |
//! | `EM_HOST_ABI_VERSION`               | [`EM_HOST_ABI_VERSION`]       |
//! | `EM_HOST_MODULE_NAME`               | [`EM_HOST_MODULE_NAME`]       |
//! | `EM_HOST_FUNCTIONS`                 | [`EM_HOST_FUNCTIONS`]         |
//! | `em_host_abi_version()`             | [`abi_version`]               |
//! | `em_host_module_version(name)`      | [`module_version`]            |
//! | `em_host_negotiate(requested, ...)` | [`negotiate`]                 |
//! | `em_host_conformance(module, ...)`  | [`conformance_report`]        |
//!
//! A compatible change (adding a host key, widening an argument) bumps the
//! module version; an incompatible change bumps [`EM_ABI_VERSION`] and adds the
//! old version to the rejection range below [`EM_ABI_MIN_VERSION`].

use crate::value::Value;
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

/// Current stable ABI version implemented by both the Rust core and the C
/// bootstrap runtime.  Mirrors `EM_ABI_VERSION` in `bootstrap-c/abi.h`.
pub const EM_ABI_VERSION: u32 = 1;
/// Oldest ABI version this core can execute.  Mirrors `EM_ABI_MIN_VERSION`.
pub const EM_ABI_MIN_VERSION: u32 = 1;
/// Version of the native `host` module contract.  Mirrors
/// `EM_HOST_ABI_VERSION`.
pub const EM_HOST_ABI_VERSION: u32 = 1;
/// Name under which the ABI host module is imported.  Mirrors
/// `EM_HOST_MODULE_NAME`.
pub const EM_HOST_MODULE_NAME: &str = "host";
/// The complete, ordered set of keys required on the `host` module.  Mirrors
/// `EM_HOST_FUNCTIONS`.  Every key must be a native function; no extras are
/// permitted in a conforming module.
pub const EM_HOST_FUNCTIONS: &[&str] = &[
    "args",
    "env",
    "readFile",
    "writeFile",
    "readBytes",
    "writeBytes",
    "stdout",
    "stderr",
    "exit",
    "cwd",
    "tempDir",
    "pid",
];

/// Idiomatic aliases used inside the Rust core; the `EM_*` names above are kept
/// so source that follows the C header can be transliterated mechanically.
pub const ABI_VERSION: u32 = EM_ABI_VERSION;
pub const ABI_MIN_VERSION: u32 = EM_ABI_MIN_VERSION;
pub const HOST_ABI_VERSION: u32 = EM_HOST_ABI_VERSION;
pub const HOST_MODULE_NAME: &str = EM_HOST_MODULE_NAME;
pub const HOST_FUNCTIONS: &[&str] = EM_HOST_FUNCTIONS;

/// Every ABI version this core accepts, oldest first.
pub fn supported_versions() -> &'static [u32] {
    &[EM_ABI_VERSION]
}

/// Reasons why a module or an image cannot use this ABI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiError {
    /// The requested ABI version is outside `[MIN, MAX]`.
    UnsupportedVersion { requested: u32, min: u32, max: u32 },
    /// The requested native module is not part of the stable ABI.
    UnknownModule(String),
    /// The module is known but the requested module version is unsupported.
    UnsupportedModuleVersion {
        module: String,
        requested: u32,
        supported: u32,
    },
}

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion {
                requested,
                min,
                max,
            } => write!(
                f,
                "unsupported C ABI version {requested}; supported versions are {min}..{max}"
            ),
            Self::UnknownModule(name) => write!(f, "unknown ABI module '{name}'"),
            Self::UnsupportedModuleVersion {
                module,
                requested,
                supported,
            } => write!(
                f,
                "unsupported version {requested} for ABI module '{module}'; this host provides {supported}"
            ),
        }
    }
}

impl Error for AbiError {}

/// The version pair agreed by a successful negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiation {
    /// The stable ABI version both sides will use.
    pub abi: u32,
    /// The version of the negotiated native module contract.
    pub module: u32,
}

/// Mirror of `em_host_abi_version()`: the ABI version this host implements.
pub fn abi_version() -> u32 {
    EM_ABI_VERSION
}

/// Mirror of `em_host_module_version(name)`: the contract version of a native
/// module, or `None` when the module is not part of the stable ABI.
pub fn module_version(name: &str) -> Option<u32> {
    match name {
        EM_HOST_MODULE_NAME => Some(EM_HOST_ABI_VERSION),
        _ => None,
    }
}

/// Negotiate the stable ABI version requested by a module or an image.
///
/// A requester may ask for any version up to [`EM_ABI_VERSION`]; the host
/// selects the newest version it supports that is not newer than the request.
/// Versions older than [`EM_ABI_MIN_VERSION`] are rejected rather than silently
/// upcast, so an old module never runs against changed semantics.
pub fn negotiate(requested: u32) -> Result<Negotiation, AbiError> {
    if !(EM_ABI_MIN_VERSION..=EM_ABI_VERSION).contains(&requested) {
        return Err(AbiError::UnsupportedVersion {
            requested,
            min: EM_ABI_MIN_VERSION,
            max: EM_ABI_VERSION,
        });
    }
    Ok(Negotiation {
        abi: requested,
        module: EM_HOST_ABI_VERSION,
    })
}

/// Negotiate a named native module at a specific contract version.  This is the
/// Rust counterpart of the C host's module version negotiation: a native module
/// declares both the ABI version and its own version, and the host confirms the
/// pair before handing out the module object.
pub fn negotiate_module(name: &str, version: u32) -> Result<Negotiation, AbiError> {
    let supported =
        module_version(name).ok_or_else(|| AbiError::UnknownModule(name.to_string()))?;
    if version != supported {
        return Err(AbiError::UnsupportedModuleVersion {
            module: name.to_string(),
            requested: version,
            supported,
        });
    }
    let mut negotiated = negotiate(EM_ABI_VERSION)?;
    negotiated.module = supported;
    Ok(negotiated)
}

/// Result of checking a host module against the ABI contract.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConformanceReport {
    /// Required keys that are absent from the module.
    pub missing: Vec<String>,
    /// Keys present on the module that the ABI does not define.
    pub extra: Vec<String>,
    /// Required keys whose value is not a native function.
    pub non_functions: Vec<String>,
}

impl ConformanceReport {
    /// True when the module has exactly the required keys, all native.
    pub fn is_conforming(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.non_functions.is_empty()
    }

    /// A stable, single-line summary used by `em abi --check`.
    pub fn summary(&self) -> String {
        if self.is_conforming() {
            format!(
                "host module conforms to C ABI v{EM_ABI_VERSION} ({} functions)",
                EM_HOST_FUNCTIONS.len()
            )
        } else {
            let mut parts = Vec::new();
            if !self.missing.is_empty() {
                parts.push(format!("missing: {}", self.missing.join(", ")));
            }
            if !self.extra.is_empty() {
                parts.push(format!("extra: {}", self.extra.join(", ")));
            }
            if !self.non_functions.is_empty() {
                parts.push(format!("not native: {}", self.non_functions.join(", ")));
            }
            format!("host module does not conform: {}", parts.join("; "))
        }
    }
}

/// Verify that `module` implements the stable `host` contract exactly.
///
/// This is the Rust counterpart of the C conformance test: it checks the shape
/// of the module object an image receives from `import host`.
pub fn conformance_report(module: &Value) -> ConformanceReport {
    let Value::Object(fields) = module else {
        let mut report = ConformanceReport::default();
        report.missing = EM_HOST_FUNCTIONS.iter().map(|s| s.to_string()).collect();
        return report;
    };
    let fields = fields.borrow();
    let required: BTreeSet<&str> = EM_HOST_FUNCTIONS.iter().copied().collect();
    let missing = EM_HOST_FUNCTIONS
        .iter()
        .filter(|key| !fields.contains_key(**key))
        .map(|s| s.to_string())
        .collect();
    let extra = fields
        .keys()
        .filter(|key| !required.contains(key.as_str()))
        .cloned()
        .collect();
    let non_functions = EM_HOST_FUNCTIONS
        .iter()
        .filter(|key| {
            fields
                .get(**key)
                .is_some_and(|v| !matches!(v, Value::Native(_)))
        })
        .map(|s| s.to_string())
        .collect();
    ConformanceReport {
        missing,
        extra,
        non_functions,
    }
}

/// A compact description of the ABI, printed by `em abi`.
pub fn description() -> String {
    let versions: Vec<String> = supported_versions().iter().map(|v| v.to_string()).collect();
    format!(
        "C ABI v{current} (min v{min}, supported: {versions}); \
         module '{name}' v{module} with {count} functions: {names}",
        current = abi_version(),
        min = ABI_MIN_VERSION,
        versions = versions.join(", "),
        name = HOST_MODULE_NAME,
        module = module_version(HOST_MODULE_NAME).unwrap_or(HOST_ABI_VERSION),
        count = HOST_FUNCTIONS.len(),
        names = HOST_FUNCTIONS.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn constants_match_the_c_header_contract() {
        assert_eq!(EM_ABI_VERSION, 1);
        assert_eq!(EM_ABI_MIN_VERSION, 1);
        assert_eq!(EM_HOST_ABI_VERSION, 1);
        assert_eq!(EM_HOST_MODULE_NAME, "host");
        assert_eq!(EM_HOST_FUNCTIONS.len(), 12);
        assert_eq!(ABI_VERSION, EM_ABI_VERSION);
        assert_eq!(HOST_FUNCTIONS, EM_HOST_FUNCTIONS);
    }

    #[test]
    fn current_version_negotiates() {
        let result = negotiate(EM_ABI_VERSION).unwrap();
        assert_eq!(result.abi, EM_ABI_VERSION);
        assert_eq!(result.module, EM_HOST_ABI_VERSION);
        assert_eq!(abi_version(), EM_ABI_VERSION);
    }

    #[test]
    fn unsupported_versions_are_rejected() {
        assert_eq!(
            negotiate(0),
            Err(AbiError::UnsupportedVersion {
                requested: 0,
                min: EM_ABI_MIN_VERSION,
                max: EM_ABI_VERSION,
            })
        );
        assert!(negotiate(EM_ABI_VERSION + 1).is_err());
    }

    #[test]
    fn module_version_negotiation_checks_name_and_version() {
        assert_eq!(module_version("host"), Some(EM_HOST_ABI_VERSION));
        assert_eq!(module_version("fs"), None);
        let ok = negotiate_module("host", EM_HOST_ABI_VERSION).unwrap();
        assert_eq!(ok.abi, EM_ABI_VERSION);
        assert_eq!(ok.module, EM_HOST_ABI_VERSION);
        assert_eq!(
            negotiate_module("nope", 1),
            Err(AbiError::UnknownModule("nope".to_string()))
        );
        assert!(negotiate_module("host", 2).is_err());
    }

    #[test]
    fn conformance_requires_exactly_the_native_keys() {
        let mut fields = BTreeMap::new();
        for key in EM_HOST_FUNCTIONS {
            fields.insert(
                (*key).to_string(),
                crate::runtime::native(key, |_| Ok(Value::Null)),
            );
        }
        let module = Value::new_object(fields);
        let report = conformance_report(&module);
        assert!(report.is_conforming(), "{}", report.summary());
        assert!(report.summary().contains("C ABI v1"));
    }

    #[test]
    fn conformance_reports_missing_extra_and_wrong_types() {
        let mut fields = BTreeMap::new();
        fields.insert("args".to_string(), Value::Bool(true));
        fields.insert(
            "stranger".to_string(),
            crate::runtime::native("stranger", |_| Ok(Value::Null)),
        );
        let report = conformance_report(&Value::new_object(fields));
        assert!(!report.is_conforming());
        assert!(report.missing.contains(&"pid".to_string()));
        assert_eq!(report.extra, vec!["stranger".to_string()]);
        assert!(report.non_functions.contains(&"args".to_string()));
        assert!(report.summary().contains("does not conform"));
    }

    #[test]
    fn non_object_modules_are_reported_as_missing_everything() {
        let report = conformance_report(&Value::Null);
        assert_eq!(report.missing.len(), EM_HOST_FUNCTIONS.len());
        assert!(!report.is_conforming());
    }
}
