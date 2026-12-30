use std::collections::BTreeMap;
use std::fs::read_to_string;
use std::mem;
use std::ops::RangeInclusive;
use std::process::Command;

use proc_macro2::Span;
use syn::visit::{Visit, visit_block, visit_item_mod, visit_pat_ident, visit_path};
use syn::{Attribute, Block, ItemMod, ItemUse, PatIdent, Path, Visibility, parse_file};

#[derive(Default)]
struct Check {
    lines: Vec<(usize, String)>,
    block_depth: usize,
}

impl Check {
    fn issue(&mut self, span: Span, message: &str) {
        self.lines.push((span.start().line, message.into()));
    }

    fn path(&mut self, path: &Path) {
        if path.segments.len() < 2 {
            return;
        }

        let root = &path.segments[0].ident;
        // A short module prefix may be an explicit import (fs::read).
        // Only check unambiguous roots without resolving names.
        let name = root.to_string();
        if path.leading_colon.is_some()
            || matches!(
                name.as_str(),
                "std" | "core" | "alloc" | "crate" | "self" | "super"
            )
            || name.starts_with("chess_kit_")
        {
            self.issue(root.span(), "import qualified paths at module scope");
        }
    }
}

impl<'ast> Visit<'ast> for Check {
    /// @impl: Visit::visit_pat_ident
    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        if pat
            .ident
            .to_string()
            .trim_start_matches("r#")
            .starts_with('_')
        {
            self.issue(pat.ident.span(), "use a descriptive binding or bare _");
        }
        visit_pat_ident(self, pat);
    }

    /// @impl: Visit::visit_path
    fn visit_path(&mut self, path: &'ast Path) {
        self.path(path);
        visit_path(self, path);
    }

    /// @impl: Visit::visit_attribute
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    /// @impl: Visit::visit_visibility
    fn visit_visibility(&mut self, _: &'ast Visibility) {}

    /// @impl: Visit::visit_block
    fn visit_block(&mut self, block: &'ast Block) {
        self.block_depth += 1;
        visit_block(self, block);
        self.block_depth -= 1;
    }

    /// @impl: Visit::visit_item_mod
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let enclosing_depth = mem::take(&mut self.block_depth);
        visit_item_mod(self, module);
        self.block_depth = enclosing_depth;
    }

    /// @impl: Visit::visit_item_use
    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        if self.block_depth > 0 {
            self.issue(item.use_token.span, "place imports at module scope");
        }
    }
}

fn git(args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

fn changed(diff: &str) -> BTreeMap<String, Vec<RangeInclusive<usize>>> {
    let mut result = BTreeMap::<String, Vec<RangeInclusive<usize>>>::new();
    let mut path = None;
    for line in diff.lines() {
        if path.is_none()
            && let Some(name) = line.strip_prefix("+++ b/")
        {
            path = Some(name.trim_end_matches('\t').to_owned());
        } else if line.starts_with("diff --git ") {
            path = None;
        } else if line.starts_with("@@ ")
            && let Some(p) = &path
            && let Some(added) = line.split_whitespace().find(|s| s.starts_with('+'))
        {
            let mut fields = added[1..].split(',');
            if let Ok(start) = fields.next().unwrap_or("").parse::<usize>() {
                let count = fields.next().unwrap_or("1").parse::<usize>().unwrap_or(0);
                if count > 0 {
                    result
                        .entry(p.clone())
                        .or_default()
                        .push(start..=start + count - 1);
                }
            }
        }
    }
    result
}

/// `run` checks added Rust lines in tracked and untracked files.
///
/// @param: base - target revision used to find the merge base
/// @return: success or a diff, parse or style error
/// @side-effects: reads Git state and prints diagnostics
pub(super) fn run(base: &str) -> Result<(), String> {
    let base = git(&["merge-base", base, "HEAD"])?;
    let diff = git(&[
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-ext-diff",
        "--no-color",
        "--dst-prefix=b/",
        "--find-renames",
        "--unified=0",
        base.trim(),
        "--",
        "*.rs",
    ])?;
    let mut changes = changed(&diff);
    for path in git(&[
        "-c",
        "core.quotePath=false",
        "ls-files",
        "--others",
        "--exclude-standard",
        "--",
        "*.rs",
    ])?
    .lines()
    {
        changes.entry(path.into()).or_default().push(1..=usize::MAX);
    }
    let mut failed = false;
    for (path, ranges) in changes {
        let source = read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let syntax = parse_file(&source).map_err(|e| format!("{path}: {e}"))?;
        let mut check = Check::default();
        check.visit_file(&syntax);
        for (line, message) in check.lines {
            if ranges.iter().any(|r| r.contains(&line)) {
                eprintln!("{path}:{line}: {message}");
                failed = true;
            }
        }
    }
    if failed {
        Err("new Rust style violations".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_avoids_comments_strings_imports_and_unnamed_patterns() {
        let source = r#"
use std::num::NonZeroU64;
fn method(_: u64, _named: u64) {
    let text = "std::thing";
    // std::thing
    use std::io;
    let _binding = std::num::NonZeroU64::new(2);
    let _: super::Thing = Thing::new();
}
"#;
        let mut check = Check::default();
        check.visit_file(&parse_file(source).unwrap());
        assert_eq!(check.lines.len(), 5);
        assert!(check.lines.iter().any(|(n, _)| *n == 3));
    }

    #[test]
    fn imported_modules_associated_paths_and_bare_patterns_are_allowed() {
        let mut check = Check::default();
        check.visit_file(
            &parse_file("use std::fs; fn f(_: u8) { let _ = usize::MAX; let _ = String::new(); let _ = fs::read(path); }").unwrap(),
        );
        assert!(check.lines.is_empty());
    }

    #[test]
    fn recognizes_workspace_and_relative_paths() {
        let source = r#"
impl crate::PositionHistory for Position {}
fn run(_: chess_kit_engine::EngineError) {
    let _ = super::UciMove::from(mv);
}
"#;
        let mut check = Check::default();
        check.visit_file(&parse_file(source).unwrap());
        assert_eq!(check.lines.len(), 3);
    }

    #[test]
    fn nested_module_imports_keep_their_own_scope() {
        let mut check = Check::default();
        check.visit_file(
            &parse_file("fn f() { mod helper { use std::fs; }\nuse std::io; }").unwrap(),
        );
        assert_eq!(check.lines, [(2, "place imports at module scope".into())]);
    }

    #[test]
    fn renamed_files_only_check_modified_lines() {
        let changes = changed(
            "diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -2 +2,2 @@\n+line\n+line\n",
        );
        assert_eq!(changes["new.rs"], vec![2..=3]);
        assert!(
            changed(
                "diff --git a/a.rs b/b.rs\nsimilarity index 100%\nrename from a.rs\nrename to b.rs"
            )
            .is_empty()
        );
    }
}
