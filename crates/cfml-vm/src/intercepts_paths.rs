//! `contractPath()`: the inverse of `expandPath()`.
//!
//! It needs the mappings and the web root, so it is VM-intercepted. Ported from
//! Lucee's `ContractPath.call`:
//!
//! - a path that does not exist comes back unchanged;
//! - otherwise the mapping that holds it names it: the mapping's virtual path
//!   plus the rest, with no trailing slash (`/x/y.cfm`, `/x`, and `""` for the
//!   web root itself);
//! - a path outside every mapping is given relative to the web root
//!   (`../../etc/hosts`), as Lucee's root mapping does.

use super::*;

/// Names this module handles. Every one returns: there is no fall-through.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "contractpath")
}

impl CfmlVirtualMachine {
    pub(crate) fn dispatch_paths(&mut self, name_lower: &str, args: Vec<CfmlValue>) -> CfmlResult {
        match name_lower {
            "contractpath" => {
                let abs = args.first().map(|v| v.as_string()).unwrap_or_default();
                Ok(CfmlValue::string(self.contract_path(&abs)))
            }
            _ => Err(intercepts_common::unhandled()),
        }
    }

    fn contract_path(&self, abs: &str) -> String {
        if abs.is_empty() || !self.vfs.exists(abs) {
            return abs.to_string();
        }
        let target = self.comparable_path(abs);

        // Mappings, the most specific (longest physical path) first. The web
        // root stands for `/`: the implicit `/` mapping (the Application.cfc's
        // folder) is skipped, as `expandPath()` skips it, so the two stay
        // inverses.
        let mut roots: Vec<(String, std::path::PathBuf)> = self
            .mappings
            .iter()
            .filter(|m| m.name != "/")
            .map(|m| (m.name.clone(), self.comparable_path(&m.path)))
            .collect();
        let webroot = self.contract_webroot();
        if let Some(w) = &webroot {
            roots.push(("/".to_string(), self.comparable_path(&w.to_string_lossy())));
        }
        roots.sort_by_key(|(_, p)| std::cmp::Reverse(p.components().count()));

        for (virtual_name, physical) in &roots {
            if let Ok(rest) = target.strip_prefix(physical) {
                let virtual_name = virtual_name.trim_end_matches('/');
                let rest = rest.to_string_lossy().replace('\\', "/");
                return if rest.is_empty() {
                    virtual_name.to_string()
                } else {
                    format!("{}/{}", virtual_name, rest)
                };
            }
        }

        // Outside every mapping: relative to the web root.
        match webroot {
            Some(w) => {
                let base = self.comparable_path(&w.to_string_lossy());
                let up = base.components().count();
                let common = base
                    .components()
                    .zip(target.components())
                    .take_while(|(a, b)| a == b)
                    .count();
                let mut out: Vec<String> = vec!["..".to_string(); up - common];
                out.extend(
                    target
                        .components()
                        .skip(common)
                        .map(|c| c.as_os_str().to_string_lossy().to_string()),
                );
                out.join("/")
            }
            None => abs.to_string(),
        }
    }

    /// The web root `contractPath()` measures from: the server's, or in CLI
    /// mode the entry template's folder (as `expandPath( "/" )` uses).
    fn contract_webroot(&self) -> Option<std::path::PathBuf> {
        if let Some(w) = self.server_state.as_ref().and_then(|s| s.webroot.as_ref()) {
            return Some(w.clone());
        }
        self.base_template_path
            .as_deref()
            .or(self.source_file.as_deref())
            .and_then(|s| std::path::Path::new(s).parent())
            .map(|p| p.to_path_buf())
    }

    /// A path resolved through links where it exists (macOS's `/var` is
    /// `/private/var`), else normalised as written, so a mapping and a path
    /// that name one folder compare equal.
    fn comparable_path(&self, p: &str) -> std::path::PathBuf {
        match self.canonicalize_cached(p) {
            Ok(c) => std::path::PathBuf::from(c),
            Err(_) => Self::lexically_normalize_path(std::path::Path::new(p)),
        }
    }
}
