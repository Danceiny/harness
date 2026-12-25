//! Providers: an executable named in a manifest, or the built-in local command.
//!
//! A manifest is TOML, in `.harness/providers/<name>.toml` (the repository) or
//! `<engineer home>/providers/<name>.toml` (this engineer); the repository's wins.
//!
//! ```toml
//! name = "lane"
//! command = "providers/lane.sh"      # relative to the manifest's directory, or on PATH
//! dimensions = ["code", "route"]
//! ops = ["discover", "identify", "health", "prepare"]
//! owner = "platform team"
//! timeout_s = 60
//! [scenario]                         # the authorization scenario of each operation that changes something
//! prepare = "shared-change"
//! act = "irreversible"
//! ```
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::protocol::{Op, Request, Response};
use super::Fingerprint;
use crate::util::Result;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub name: String,
    pub command: String,
    pub dimensions: Vec<String>,
    pub ops: Vec<Op>,
    pub owner: String,
    pub timeout_s: u64,
    pub scenario: BTreeMap<String, String>,
    /// Where the manifest was read from; not in the file.
    #[serde(skip)]
    pub path: PathBuf,
}

impl Manifest {
    /// Read and check one manifest: a name of letters, digits, `-` and `_`; a command; known
    /// dimensions; every operation that is not read-only names a scenario.
    pub fn load(path: &Path) -> Result<Manifest> {
        let _ = path;
        crate::bail!("testbed::provider::Manifest::load is not written yet")
    }

    pub fn supports(&self, op: Op) -> bool {
        self.ops.contains(&op)
    }
}

/// Every manifest visible from `root`: the repository's, then this engineer's not shadowed by one.
/// A manifest that does not load is returned as an error line, not dropped.
pub fn catalogue(root: &Path) -> (Vec<Manifest>, Vec<String>) {
    let _ = root;
    (Vec::new(), Vec::new())
}

/// Call `op` on the provider: write the request as one JSON line to the executable's stdin, read one
/// JSON object from its stdout, within the manifest's timeout (default 60 s). The request's `v` and
/// `op` and `provider` are filled in. An operation the manifest does not list is refused without
/// running anything. A process that fails, times out or prints no JSON object is an error naming the
/// provider and the operation; its stderr's last line is in the message.
pub fn call(manifest: &Manifest, op: Op, request: Request) -> Result<Response> {
    let _ = (manifest, op, request);
    crate::bail!("testbed::provider::call is not written yet")
}

/// The built-in provider `local`: identify by running a shell command per key in `root`, taking its
/// first line, as `on`/`read` did before H8. No version (the record says such facts are unversioned).
/// The commands are `key → command`; a key with no command is an error naming `read.<key>`.
pub fn identify_local(root: &Path, keys: &[String], commands: &BTreeMap<String, String>) -> Result<Fingerprint> {
    let _ = (root, keys, commands);
    crate::bail!("testbed::provider::identify_local is not written yet")
}

/// One level of the conformance kit, with what was seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelResult {
    /// `L0` … `L4`.
    pub level: String,
    pub passed: bool,
    /// What was run and what it showed, one line each.
    pub notes: Vec<String>,
}

/// Run the conformance kit against a provider, level by level, stopping at the first that fails.
/// L0: the manifest loads. L1: two identifies of one instance agree; an identify of another instance
/// (from `discover`, when there are two) differs. L2: a conditional prepare with a stale version is
/// refused with `conflict`; of two claims of one resource, one wins; a stale token is refused.
/// L3: after prepare, identify reads the target; after compensate with the undo effect, it reads the
/// original. L4: act, observe, compensate leave no effect. A level whose operations the manifest does
/// not list is reported as not attempted, and the run stops there.
/// Returns the levels attempted; the reached level is the last that passed.
pub fn conform(manifest: &Manifest) -> Vec<LevelResult> {
    let _ = manifest;
    Vec::new()
}
