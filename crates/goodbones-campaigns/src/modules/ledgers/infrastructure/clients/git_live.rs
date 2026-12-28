//! Git over the `git` binary (`git.client-live.ts`), each run a process handed a list of
//! arguments. What a user names is resolved to a commit first, and only the commit is passed on.

#![expect(
    clippy::disallowed_methods,
    reason = "a base tree is a folder on the disk"
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use goodbones_core::kernel::js_text::decode_text;
use goodbones_core::kernel::js_text::is_js_whitespace;
use goodbones_core::kernel::paths::resolve;
use goodbones_core::ports::file_system::{FileSystem, ReadError};

use super::git_process::{DIFF, LOG, git};
use crate::modules::ledgers::domain::git::{Commit, Diff, Unreadable, path_of};
use crate::modules::ledgers::domain::ports::clients::{GitClient, GitFailed, MaterializedTree};

pub struct GitLive {
    repo_root: String,
}

impl GitLive {
    pub fn new(repo_root: &str) -> Self {
        Self {
            repo_root: repo_root.to_owned(),
        }
    }

    fn ask(&self, args: &[&str]) -> Result<String, GitFailed> {
        let failed = || GitFailed::Command(format!("git {}", args.join(" ")));
        let run = git(&self.repo_root)
            .args(args)
            .output()
            .map_err(|_| failed())?;
        if run.status.success() {
            Ok(decode_text(&run.stdout))
        } else {
            Err(failed())
        }
    }

    /// Where the tool runs, as `git rev-parse` says it: `--show-prefix` is empty at the top of the
    /// repository, and else the folders down from it, each ending in `/`. Only the line's own end
    /// is dropped, since a folder's name may end in a space.
    fn place(&self, asked: &str) -> Result<String, GitFailed> {
        let mut said = self.ask(&["rev-parse", asked])?;
        if said.ends_with('\n') {
            said.pop();
        }
        Ok(said)
    }

    /// Puts in a laid-out tree each `.gitignore` of the commit that its archive left out, as one
    /// does for an `export-ignore`: the walk of the tree reads them, as that of the checkout does.
    fn put_ignores(&self, commit: &str, tree: &Path) -> Result<(), GitFailed> {
        let listed = self.ask(&["ls-tree", "-r", "-z", "--full-tree", commit])?;
        for entry in listed.split('\0') {
            let Some((stated, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut stated = stated.split(' ');
            let (mode, sha) = (stated.next().unwrap_or_default(), stated.nth(1));
            let at = tree.join(path);
            // Its folder is not there where that was left out too, and then there is nothing in it.
            // One that is a symbolic link says nothing to git.
            let is_left_out = at.file_name().is_some_and(|name| name == ".gitignore")
                && mode.starts_with("100")
                && at.symlink_metadata().is_err()
                && at.parent().is_some_and(Path::is_dir);
            if let Some(sha) = sha.filter(|_| is_left_out) {
                let text = self.ask(&["cat-file", "blob", sha])?;
                std::fs::write(&at, text)
                    .map_err(|error| GitFailed::Command(format!("write: {error}")))?;
            }
        }
        Ok(())
    }

    /// The configuration that turns off every filter a `.gitattributes` may name (git-lfs is one),
    /// for the files of a commit that are laid out to be resolved through and not read. Empty
    /// where none is set up, which git says by failing.
    fn without_filters(&self) -> Vec<String> {
        let keys = self
            .ask(&[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                r"^filter\.",
            ])
            .unwrap_or_default();
        let drivers: BTreeSet<&str> = keys
            .split('\0')
            .filter_map(|key| key.rsplit_once('.'))
            .map(|(driver, _)| driver)
            .filter(|driver| driver.contains('.'))
            .collect();
        drivers
            .into_iter()
            .flat_map(|driver| ["smudge=", "process=", "required=false"].map(|set| (driver, set)))
            .flat_map(|(driver, set)| ["-c".to_owned(), format!("{driver}.{set}")])
            .collect()
    }
}

/// A commit's tree, from the folder the tool runs in: `./` is what says so to git.
struct GitTree<'g> {
    git: &'g GitLive,
    commit: &'g str,
}

impl GitTree<'_> {
    fn named(&self, path: &str) -> String {
        format!("{}:./{path}", self.commit)
    }
}

impl FileSystem for GitTree<'_> {
    fn exists(&self, path: &str) -> bool {
        self.git.ask(&["cat-file", "-e", &self.named(path)]).is_ok()
    }

    fn is_file(&self, path: &str) -> bool {
        let kind = self.git.ask(&["cat-file", "-t", &self.named(path)]);
        kind.is_ok_and(|one| one.trim() == "blob")
    }

    fn read_text(&self, path: &str) -> Result<String, ReadError> {
        self.git
            .ask(&["show", &self.named(path)])
            .map_err(|_| ReadError::NotFound)
    }

    fn list(&self, dir: &str) -> Vec<String> {
        let named = self.named(dir);
        let listed = self
            .git
            .ask(&["ls-tree", "--full-tree", "--name-only", &named]);
        let mut names: Vec<String> = listed
            .unwrap_or_default()
            .split('\n')
            .filter_map(path_of)
            .collect();
        names.sort_by(|left, right| goodbones_core::kernel::ordering::compare_utf16(left, right));
        names
    }
}

/// The paths git printed, one to a line.
fn paths_of<'t>(lines: impl Iterator<Item = &'t str>) -> Result<Vec<String>, Unreadable> {
    lines
        .filter(|line| !line.is_empty())
        .map(|line| path_of(line).ok_or_else(|| Unreadable(line.to_owned())))
        .collect()
}

impl GitClient for GitLive {
    fn commit_of(&self, named: &str) -> Result<String, GitFailed> {
        let none = || GitFailed::NoCommit(named.to_owned());
        if named.is_empty() || named.starts_with('-') {
            return Err(none());
        }
        let object = |named: &str| {
            let found = self
                .ask(&["rev-parse", "--verify", "--quiet", named])
                .ok()?;
            let found = found.trim();
            let sha = !found.is_empty() && found.bytes().all(|one| one.is_ascii_hexdigit());
            sha.then(|| found.to_owned())
        };
        // The name first and then its commit: `:/text^{commit}` would look for that very text. A
        // short sha that a blob or a tree shares names nothing until git is told a commit is meant;
        // no other name is asked again, since the hint's brace would close `HEAD@{2`.
        let short = named.len() >= 4 && named.bytes().all(|one| one.is_ascii_hexdigit());
        let asked = match object(named) {
            Some(sha) => format!("{sha}^{{commit}}"),
            None if short => format!("{named}^{{commit}}"),
            None => return Err(none()),
        };
        object(&asked).ok_or_else(none)
    }

    fn diff(&self, base: Option<&str>) -> Result<Diff, GitFailed> {
        let against = self.commit_of(base.unwrap_or("HEAD"))?;
        let text = self.ask(&[&DIFF[..], &[&against, "--"]].concat())?;
        let untracked = self.ask(&["ls-files", "--others", "--exclude-standard"])?;
        Ok(Diff {
            base: base.map(ToOwned::to_owned),
            against,
            ..Diff::parse(&text)?.with_untracked(paths_of(untracked.split('\n'))?)
        })
    }

    fn tree_at<'g>(&'g self, commit: &'g str) -> Box<dyn FileSystem + 'g> {
        Box::new(GitTree { git: self, commit })
    }

    fn materialize(&self, commit: &str) -> Result<MaterializedTree, GitFailed> {
        let failed = |what: &str| GitFailed::Command(what.to_owned());
        let folder = tempfile::Builder::new()
            .prefix("goodbones-base-")
            .tempdir()
            .map_err(|error| failed(&format!("mkdtemp: {error}")))?;
        let tree = folder
            .path()
            .canonicalize()
            .map_err(|error| failed(&format!("realpath: {error}")))?
            .join("tree");
        // Below the top of the repository the whole commit is laid out: a tsconfig extends one
        // above the manifest's folder, and a package may be installed there. What is outside the
        // folder is laid out without its filters, so that one that fails there fails nothing here.
        let prefix = self.place("--show-prefix")?;
        let top = if prefix.is_empty() {
            self.repo_root.clone()
        } else {
            self.place("--show-toplevel")?
        };
        let bare = if prefix.is_empty() {
            Vec::new()
        } else {
            self.without_filters()
        };
        std::fs::create_dir(&tree).map_err(|error| failed(&format!("mkdir: {error}")))?;
        lay_out(&top, commit, &tree, &bare, None)?;
        // The folder's own files again, as its filters have them. Asked for from the top, since
        // git run in the folder would match the attributes against paths without its name; and
        // only if the commit has it, since git fails on a path that matches nothing.
        let held = || self.ask(&["cat-file", "-e", &format!("{commit}:./")]);
        if !bare.is_empty() && held().is_ok() {
            let own = format!(":(top,literal){}", prefix.trim_end_matches('/'));
            lay_out(&top, commit, &tree, &[], Some(&own))?;
        }
        self.put_ignores(commit, &tree)?;
        let mut at = PathBuf::new();
        for name in std::iter::once("").chain(prefix.split_terminator('/')) {
            at.push(name);
            let here = tree.join(&at);
            // A link would lead out of the tree, and into what is not the commit's.
            if here.symlink_metadata().is_ok_and(|one| one.is_symlink()) {
                let link = format!("cd {}, a symbolic link at {commit}", at.display());
                return Err(failed(&link));
            }
            // The folder may be newer than the commit.
            std::fs::create_dir_all(&here).map_err(|error| failed(&format!("mkdir: {error}")))?;
        }
        let checkout = Path::new(&top)
            .canonicalize()
            .map_err(|error| failed(&format!("realpath: {error}")))?;
        let mut layout = Layout {
            top: &checkout,
            tree: &tree,
            mirrored: BTreeSet::new(),
        };
        link_every_modules(&checkout, &tree, &mut layout)
            .map_err(|error| failed(&format!("ln: {error}")))?;
        // Where the repository ends, for what reads its `.gitignore` files: they count from its top
        // down, and the checkout they are read in has its `.git` there.
        std::fs::create_dir_all(tree.join(".git"))
            .map_err(|error| failed(&format!("mkdir: {error}")))?;
        // Collected again, to end in no `/`.
        let root: PathBuf = tree.join(&at).components().collect();
        Ok(MaterializedTree {
            root: root.to_string_lossy().into_owned(),
            kept: Box::new(folder),
        })
    }

    fn state_files(&self) -> Vec<String> {
        // A commit moves the branch and leaves `HEAD` as it is, but writes the index, and `HEAD`'s
        // log where one is kept. In a linked worktree each is somewhere else, which git knows.
        ["HEAD", "index", "logs/HEAD"]
            .iter()
            .filter_map(|name| self.ask(&["rev-parse", "--git-path", name]).ok())
            .map(|path| resolve(&self.repo_root, path.trim_end_matches('\n')))
            .collect()
    }

    fn commits_touching(
        &self,
        paths: &[String],
        since: Option<&str>,
    ) -> Result<Vec<Commit>, GitFailed> {
        let range = since
            .map(|since| self.commit_of(since))
            .transpose()?
            .map(|since| format!("{since}..HEAD"));
        let mut args = LOG.to_vec();
        args.extend([
            "--relative",
            "--reverse",
            "--format=%x00%H%x09%aI%x09%s",
            "--name-only",
        ]);
        args.extend(range.as_deref());
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
        let log = self.ask(&args)?;
        log.split('\0')
            .filter(|block| !block.trim_matches(is_js_whitespace).is_empty())
            .map(|block| {
                let mut lines = block.split('\n');
                let mut head = lines.next().unwrap_or_default().splitn(3, '\t');
                let mut field = || head.next().unwrap_or_default().to_owned();
                Ok(Commit {
                    sha: field(),
                    at: field(),
                    subject: field(),
                    files: paths_of(lines)?,
                })
            })
            .collect()
    }
}

/// What a commit holds, or what it holds under one pathspec, laid out in a folder that is there,
/// by way of an archive beside it. git writes the archive to a file and tar reads that,
/// rather than one piped to the other: a tar may stop at the marker that ends an archive, and git,
/// still writing the padding after it, would be killed and seem to have failed.
fn lay_out(
    top: &str,
    commit: &str,
    into: &Path,
    config: &[String],
    only: Option<&str>,
) -> Result<(), GitFailed> {
    let archive = into.with_extension("tar");
    let named = Path::new("..").join(archive.file_name().unwrap_or_default());
    let failed = |what: &str| GitFailed::Command(what.to_owned());
    let asked = format!("git archive {commit}");
    let archived = git(top)
        .args(config)
        .args(["archive", "--format=tar", "-o"])
        .arg(&archive)
        .arg(commit)
        .args(only)
        .stdout(Stdio::null())
        .status();
    if !archived.is_ok_and(|status| status.success()) {
        return Err(failed(&asked));
    }
    // `tar` without `-P` writes under the folder alone: it refuses an absolute path, a `..` and a
    // path through a link it has just made. Named relative to the folder: some tars read `C:` as
    // a host.
    let extracted = Command::new("tar")
        .args(["-x", "-f"])
        .arg(named)
        .current_dir(into)
        .env_remove("TAR_OPTIONS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !extracted.is_ok_and(|status| status.success()) {
        return Err(failed(&format!("{asked}, tar -x")));
    }
    std::fs::remove_file(archive).map_err(|error| failed(&format!("rm: {error}")))
}

/// What a base tree's `node_modules` are laid out against (`Layout` in `git.client-live.ts`): the
/// checkout's top, the tree, and the packages of the tree whose entry points are already put in.
struct Layout<'l> {
    top: &'l Path,
    tree: &'l Path,
    mirrored: BTreeSet<PathBuf>,
}

type Manifest = serde_json::Map<String, serde_json::Value>;

/// The `package.json` in a folder (`manifestOf`), or `None` where it has none that reads as one.
fn manifest_of(folder: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(folder.join("package.json")).ok()?;
    match serde_json::from_str(&text).ok()? {
        serde_json::Value::Object(fields) => Some(fields),
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_)
        | serde_json::Value::Array(_) => None,
    }
}

fn name_of(manifest: Option<&Manifest>) -> Option<&str> {
    manifest?.get("name")?.as_str()
}

/// The fields of a `package.json` that name what an import of the package resolves to.
const ENTRY_FIELDS: [&str; 5] = ["main", "module", "types", "typings", "exports"];

/// A path a package names (`inPackage`), relative to its folder and with no `.` or `..` in it;
/// `None` where it is the folder itself or leaves it.
fn in_package(named: &str) -> Option<String> {
    if named.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in named.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The extensions the TypeScript pack's resolver tries by default (`DEFAULT_EXTENSIONS` in
/// `goodbones-typescript`), which a scope's own `extensions` option is not read here to change,
/// and the declarations TypeScript looks for beside a script.
const EXTENSIONS: [&str; 7] = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".json"];
const DECLARED: [(&str, &str); 3] = [(".js", ".d.ts"), (".mjs", ".d.mts"), (".cjs", ".d.cts")];

/// The files a resolver may read for one a package names (`filesFor`): the file, with its
/// declarations beside a script; and where it has no extension the resolver knows, the file with
/// each extension and the folder's index with each, as the resolver tries them.
fn files_for(file: &str) -> Vec<String> {
    if let Some(extension) = EXTENSIONS.into_iter().find(|one| file.ends_with(one)) {
        let declared = DECLARED
            .into_iter()
            .find(|(script, _)| *script == extension);
        let stem = file.strip_suffix(extension).unwrap_or(file);
        return std::iter::once(file.to_owned())
            .chain(declared.map(|(_, types)| format!("{stem}{types}")))
            .collect();
    }
    let tried = [file.to_owned(), format!("{file}/index")]
        .into_iter()
        .flat_map(|stem| {
            EXTENSIONS
                .into_iter()
                .chain([".d.ts"])
                .map(move |one| format!("{stem}{one}"))
        });
    std::iter::once(file.to_owned()).chain(tried).collect()
}

/// The files a package's entry fields name, relative to its folder, with those a resolver tries
/// for each (`entryPointsOf`): `dist/index.d.ts` for `"types": "./dist/index.d.ts"`,
/// `dist/index.js` among them for `"main": "./dist/index"`. The package's own `index` where it
/// names none. A wildcard subpath of `exports` (`"./*": "./dist/*.js"`) names no file that can be
/// listed, so nothing is taken from one.
fn entry_points_of(manifest: &Manifest) -> BTreeSet<String> {
    fn visit(value: &serde_json::Value, named: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => {
                named.extend((!text.contains('*')).then(|| in_package(text)).flatten());
            }
            serde_json::Value::Array(values) => values.iter().for_each(|one| visit(one, named)),
            serde_json::Value::Object(fields) => fields.values().for_each(|one| visit(one, named)),
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            }
        }
    }
    let mut named = Vec::new();
    for field in ENTRY_FIELDS {
        if let Some(value) = manifest.get(field) {
            visit(value, &mut named);
        }
    }
    if named.is_empty() {
        named.push("index".to_owned());
    }
    named.iter().flat_map(|one| files_for(one)).collect()
}

/// A workspace package's entry points that git does not track (`mirrorEntryPoints`), such as the
/// `dist/index.d.ts` a build writes and `.gitignore` names, are not in the commit's copy of it.
/// Each file the copy's `package.json` names, or a resolver tries for one, that the checkout has
/// is copied there, path by path, so that an import of the package resolves at the base as it
/// did. Copied and not linked: a command run in the tree may write over them, and must not write
/// over the checkout's. What cannot be put there, or would lie outside the tree, is left out. No
/// base side is kept here, so whether every entry point is the commit's (`fromCommit`) is not
/// asked.
fn mirror_entry_points(relative: &Path, manifest: &Manifest, layout: &mut Layout<'_>) {
    if !layout.mirrored.insert(relative.to_path_buf()) {
        return;
    }
    for file in entry_points_of(manifest) {
        let at = layout.tree.join(relative).join(&file);
        let from = layout.top.join(relative).join(&file);
        if at.symlink_metadata().is_ok() || !from.is_file() {
            continue;
        }
        let Some(folder) = at.parent() else {
            continue;
        };
        let inside = std::fs::create_dir_all(folder)
            .and_then(|()| folder.canonicalize())
            .is_ok_and(|real| real.starts_with(layout.tree));
        if inside {
            // Left out where it cannot be copied.
            let _ = std::fs::copy(&from, &at);
        }
    }
}

/// Where the laid-out tree has what a link of the checkout leads to (`inTree`). A link that leads
/// into the repository, and not into a `node_modules` of it, leads to a workspace package: the
/// base tree's copy of it, not the checkout's, is what an import of it resolved to there. It is
/// the same package where the commit has a `package.json` at that path with the name the
/// checkout's has. Where it does not (a package newer than the commit, one moved since or another
/// in its place, one whose manifest git does not track, a folder that is no package), `None`: the
/// link then leads where it does from the checkout.
fn in_tree(link: &Path, layout: &mut Layout<'_>) -> Option<PathBuf> {
    let real = link.canonicalize().ok()?;
    let relative = real.strip_prefix(layout.top).ok()?.to_path_buf();
    if relative
        .components()
        .any(|part| part.as_os_str() == "node_modules")
    {
        return None;
    }
    let there = layout.tree.join(&relative);
    let manifest = manifest_of(&there)?;
    let name = name_of(Some(&manifest))?;
    if Some(name) != name_of(manifest_of(&real).as_ref()) {
        return None;
    }
    mirror_entry_points(&relative, &manifest, layout);
    Some(there)
}

fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, at);
    #[cfg(windows)]
    return if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, at)
    } else {
        std::os::windows::fs::symlink_file(target, at)
    };
}

/// What is at a path, gone: a folder with what it holds, or a link alone.
fn remove(at: &Path) -> std::io::Result<()> {
    match at.symlink_metadata() {
        Ok(held) if held.is_dir() => std::fs::remove_dir_all(at),
        Ok(_) => std::fs::remove_file(at),
        Err(_) => Ok(()),
    }
}

/// The entries of a `node_modules` of the checkout, each linked into `copy` one by one, so that a
/// workspace package's link leads into the laid-out tree (`in_tree`). An `@scope` folder is
/// opened, as a package manager lays a scoped package out. Nothing deeper is: pnpm's `.pnpm` holds
/// links of the same kind, but only a file under `.pnpm` looks up through them, and no file of
/// the tree is under it. An entry that cannot be read so is linked whole, and one that cannot be
/// linked either is left out: a package manager may be at work.
fn link_entries(
    modules: &Path,
    copy: &Path,
    layout: &mut Layout<'_>,
    scoped: bool,
) -> std::io::Result<()> {
    std::fs::create_dir(copy)?;
    let mut names = std::fs::read_dir(modules)?
        .map(|one| one.map(|one| one.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    for name in names {
        let from = modules.join(&name);
        let at = copy.join(&name);
        let placed = from.symlink_metadata().and_then(|held| {
            if !scoped && name.to_string_lossy().starts_with('@') && held.is_dir() {
                link_entries(&from, &at, layout, true)
            } else {
                let there = held.is_symlink().then(|| in_tree(&from, layout)).flatten();
                link(there.as_deref().unwrap_or(&from), &at)
            }
        });
        if placed.is_err() {
            // Left out where it cannot be linked either.
            let _ = remove(&at).and_then(|()| link(&from, &at));
        }
    }
    Ok(())
}

/// A folder's `node_modules` in the checkout, beside that folder's copy. One the commit holds is
/// the commit's. If that is a link with nothing behind it, because it led out of the repository or
/// to what git does not track, it is made to lead where it does from the checkout. Either way it is
/// laid out entry by entry (`link_entries`), or linked whole where it cannot be read so.
fn link_modules(checkout: &Path, copy: &Path, layout: &mut Layout<'_>) -> std::io::Result<()> {
    let entry = copy.join("node_modules");
    let modules = match entry.symlink_metadata() {
        Ok(held) if !held.is_symlink() || entry.exists() => return Ok(()),
        Ok(_) => checkout.join(std::fs::read_link(&entry)?),
        Err(_) => checkout.join("node_modules"),
    };
    if !modules.is_dir() {
        return Ok(());
    }
    if entry.symlink_metadata().is_ok() {
        std::fs::remove_file(&entry)?;
    }
    if link_entries(&modules, &entry, layout, false).is_err() {
        // Left out where it cannot be linked whole either.
        let _ = remove(&entry).and_then(|()| link(&modules, &entry));
    }
    Ok(())
}

/// Every folder of the laid-out tree, from the top: where the checkout has a `node_modules`
/// beside one, so does the copy. A workspace keeps one in each of its packages, and git tracks
/// none of them. Neither a `node_modules` the commit holds nor a link is gone into.
fn link_every_modules(
    checkout: &Path,
    copy: &Path,
    layout: &mut Layout<'_>,
) -> std::io::Result<()> {
    link_modules(checkout, copy, layout)?;
    let mut folders = Vec::new();
    for one in std::fs::read_dir(copy)? {
        let one = one?;
        if one.file_type()?.is_dir() && one.file_name() != "node_modules" {
            folders.push(one.file_name());
        }
    }
    folders.sort();
    for name in folders {
        link_every_modules(&checkout.join(&name), &copy.join(&name), layout)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ledgers::domain::git::Hunk;

    struct Repo(tempfile::TempDir);

    #[test]
    fn the_files_a_commit_writes_are_named_in_a_worktree_too() {
        let repo = Repo::new();
        repo.write("a.ts", "1");
        repo.commit("one");
        let beside = tempfile::tempdir().unwrap();
        let linked = beside.path().join("linked");
        repo.run(&["worktree", "add", "-q", linked.to_str().unwrap()]);
        for root in [repo.root(), linked.to_string_lossy().into_owned()] {
            let files = GitLive::new(&root).state_files();
            assert_eq!(files.len(), 3);
            for file in files {
                assert!(Path::new(&file).is_file(), "{file}");
            }
        }
        let none = GitLive::new(&beside.path().to_string_lossy());
        assert!(none.state_files().is_empty());
    }

    impl Repo {
        fn new() -> Self {
            let repo = Self(tempfile::tempdir().unwrap());
            repo.run(&["init", "-q", "-b", "main"]);
            repo
        }

        fn root(&self) -> String {
            self.0.path().to_string_lossy().into_owned()
        }

        fn run(&self, args: &[&str]) -> String {
            let done = git(&self.root())
                .args(["-c", "user.name=me", "-c", "user.email=me@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{args:?}");
            decode_text(&done.stdout).trim().to_owned()
        }

        fn write(&self, at: &str, text: &str) {
            let full = self.0.path().join(at);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }

        fn commit(&self, subject: &str) -> String {
            self.run(&["add", "-A"]);
            self.run(&["commit", "-q", "-m", subject]);
            self.run(&["rev-parse", "HEAD"])
        }
    }

    #[test]
    fn it_resolves_a_ref_and_nothing_that_is_an_option() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        assert!(live.diff(None).is_err(), "there is no HEAD yet");
        repo.write("a.ts", "1\n");
        let first = repo.commit("one");
        repo.run(&["tag", "-a", "v1", "-m", "v1"]);
        assert_eq!(live.commit_of("v1"), Ok(first.clone()));
        for named in [
            "",
            "-R",
            "--output=x",
            "a.ts",
            "HEAD:a.ts",
            "HEAD~9",
            "main..main",
            "^main",
            ":/nothing",
            "HEAD@{2",
            "HEAD@{0",
            "HEAD@{yesterday",
        ] {
            assert_eq!(
                live.commit_of(named),
                Err(GitFailed::NoCommit(named.to_owned()))
            );
            assert!(live.diff(Some(named)).is_err(), "{named}");
            assert!(live.commits_touching(&[], Some(named)).is_err(), "{named}");
        }
        assert_eq!(live.commit_of(":/one"), Ok(first.clone()));
        assert_eq!(
            live.commit_of("HEAD^{tree}"),
            Err(GitFailed::NoCommit("HEAD^{tree}".to_owned()))
        );
        // A branch may be named almost anything, and is a name all the same.
        let odd = "x$(touch${IFS}ran);y`id`";
        repo.run(&["branch", "--", odd]);
        assert_eq!(live.commit_of(odd), Ok(first));
        assert!(live.diff(Some(odd)).is_ok());
        assert!(!repo.0.path().join("ran").exists());
    }

    /// A commit and a blob whose shas start with the same four digits, 8982.
    #[test]
    fn it_takes_a_short_sha_for_the_commit_where_a_blob_starts_with_it_too() {
        let repo = Repo::new();
        let object = |kind: &str, text: &str| {
            repo.write("object", text);
            repo.run(&["hash-object", "-t", kind, "-w", "object"])
        };
        object("tree", "");
        let commit = object(
            "commit",
            "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
             author A <a@example.com> 1 +0000\n\
             committer A <a@example.com> 1 +0000\n\nshort\n",
        );
        let blob = object("blob", "5035\n");
        assert!(commit.starts_with("8982") && blob.starts_with("8982"));
        let live = GitLive::new(&repo.root());
        assert_eq!(live.commit_of("8982"), Ok(commit));
        assert!(live.commit_of(&blob).is_err());
    }

    #[test]
    fn it_reads_the_diff_the_tree_at_a_commit_and_the_log() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        repo.write("src/a.ts", "1\n2\n");
        repo.write("src/b.ts", "1\n");
        let first = repo.commit("one");
        repo.write("src/a.ts", "1\n3\n");
        let second = repo.commit("two\twith a tab");
        std::fs::remove_file(repo.0.path().join("src/b.ts")).unwrap();
        repo.write("new.ts", "");

        let diff = live.diff(None).unwrap();
        assert_eq!((diff.base, diff.against), (None, second.clone()));
        assert_eq!(diff.deleted, ["src/b.ts"]);
        assert_eq!(diff.added, ["new.ts"]);
        let diff = live.diff(Some("HEAD~1")).unwrap();
        assert_eq!(diff.base.as_deref(), Some("HEAD~1"));
        assert_eq!(diff.distance("src/a.ts", 2, 2), Some(0));

        let tree = live.tree_at(&first);
        assert_eq!(tree.read_text("src/a.ts").as_deref(), Ok("1\n2\n"));
        assert!(tree.read_text("src/z.ts").is_err());
        assert!(tree.exists("src") && !tree.exists("new.ts"));
        assert!(!tree.is_file("src") && !tree.is_file("new.ts"));
        assert_eq!(tree.list("src"), ["a.ts", "b.ts"]);
        assert_eq!(tree.list("nope"), Vec::<String>::new());

        let paths = ["src/a.ts".to_owned()];
        let log = live.commits_touching(&paths, None).unwrap();
        let subjects: Vec<&str> = log.iter().map(|one| one.subject.as_str()).collect();
        assert_eq!(subjects, ["one", "two\twith a tab"]);
        assert_eq!(log[0].files, ["src/a.ts"]);
        let after = live.commits_touching(&paths, Some("HEAD~1")).unwrap();
        assert_eq!(after[0].sha, second);
    }

    /// Every way a path may be printed.
    const NAMES: [&str; 7] = [
        "plain.ts",
        "\u{e9}.ts",
        "q\"q.ts",
        "back\\slash.ts",
        "tab\tnl\n.ts",
        " edges ",
        "\u{2028}.ts",
    ];

    const LONG: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";

    const KEPT: &str = "a\nb\nc\nd\ne\nf\ng\nh\n";

    /// Where each algorithm puts the hunks differently, and where a hunk may slide.
    const ALGORITHM: [&str; 2] = [
        "const d = 4;\nconst d = 4;\n\nconst a = 1;\nthrow 1;\n\n",
        "throw 1;\nconst d = 4;\nconst a = 1;\nconst a = 1;\nconst d = 4;\nconst b = 2;\n",
    ];
    const SLIDING: [&str; 2] = [
        "start();\n\n/**\n * a\n */\na();\n",
        "start();\n\n/**\n * b\n */\nb();\n\n/**\n * a\n */\na();\n",
    ];

    /// Each of them changed every way a diff may say it.
    fn changed() -> Repo {
        let repo = Repo::new();
        // Its own text in each, so that git pairs each with itself when it moves.
        let moving = |text: &str, at: usize| text.replace('\n', &format!("-{at}\n"));
        for (at, name) in NAMES.into_iter().enumerate() {
            repo.write(&format!("edited/{name}"), LONG);
            repo.write(&format!("gone/{name}"), "x\n");
            repo.write(&format!("from/{name}"), &moving(LONG, at));
        }
        repo.write("d b/a.ts", LONG);
        repo.write("kept.ts", KEPT);
        repo.write("logo.png", "\0\u{1}");
        repo.write("mode.ts", "x\n");
        repo.write("algorithm.ts", ALGORITHM[0]);
        repo.write("sliding.ts", SLIDING[0]);
        repo.write("was-link.ts", "kept.ts");
        repo.commit("first");
        // A link as git has it, which a file replaces.
        let link = repo.run(&["rev-parse", "HEAD:was-link.ts"]);
        let entry = format!("120000,{link},was-link.ts");
        repo.run(&["update-index", "--cacheinfo", &entry]);
        repo.run(&["commit", "-q", "-m", "link"]);
        for (at, name) in NAMES.into_iter().enumerate() {
            repo.run(&["mv", &format!("from/{name}"), &format!("to {name}")]);
            repo.write(
                &format!("edited/{name}"),
                &LONG.replace('2', "two").replace('8', "eight"),
            );
            repo.write(
                &format!("to {name}"),
                &moving(&LONG.replace('5', "five"), at),
            );
            std::fs::remove_file(repo.0.path().join("gone").join(name)).unwrap();
        }
        repo.write("d b/a.ts", &LONG.replace('3', "three"));
        repo.write("kept.ts", &KEPT.replace('a', "A"));
        repo.write("copy.ts", KEPT);
        repo.write("logo.png", "\0\u{2}");
        repo.write("algorithm.ts", ALGORITHM[1]);
        repo.write("sliding.ts", SLIDING[1]);
        repo.write("was-link.ts", "1\n2\n");
        repo.run(&["add", "-A"]);
        repo.run(&["update-index", "--chmod=+x", "mode.ts"]);
        for name in NAMES {
            repo.write(&format!("untracked/{name}"), "x\n");
        }
        repo
    }

    #[test]
    fn it_reads_every_path_as_it_is_named() {
        let diff = GitLive::new(&changed().root()).diff(None).unwrap();
        let hunk = |start, end| Hunk { start, end };
        for name in NAMES {
            let edited = &diff.touched[&format!("edited/{name}")];
            assert_eq!(*edited, [hunk(2, 2), hunk(8, 8)]);
            assert_eq!(diff.touched[&format!("to {name}")], [hunk(5, 5)]);
            assert_eq!(diff.touched[&format!("untracked/{name}")], [Hunk::WHOLE]);
            assert!(diff.deleted.contains(&format!("gone/{name}")));
            assert!(diff.deleted.contains(&format!("from/{name}")));
            assert!(diff.added.contains(&format!("untracked/{name}")));
        }
        assert_eq!(diff.touched["d b/a.ts"], [hunk(3, 3)]);
        assert_eq!(diff.touched["logo.png"], [Hunk::WHOLE]);
        assert_eq!(diff.touched["copy.ts"], [hunk(1, 8)]);
        assert_eq!(diff.touched["sliding.ts"], [hunk(3, 7)]);
        // It changed type: there before and after, so neither deleted nor added.
        assert_eq!(diff.touched["was-link.ts"], [hunk(1, 2)]);
        assert_eq!(diff.touched.len(), 3 * NAMES.len() + 7);
        assert_eq!(diff.deleted.len(), 2 * NAMES.len());
        assert_eq!(diff.added.len(), NAMES.len() + 1);
    }

    #[test]
    fn it_reads_one_diff_whatever_git_is_set_to() {
        let repo = changed();
        let live = GitLive::new(&repo.root());
        let plain = live.diff(None).unwrap();
        for (key, value) in [
            ("diff.noprefix", "true"),
            ("diff.mnemonicPrefix", "true"),
            ("diff.srcPrefix", "x/"),
            ("diff.dstPrefix", "y/"),
            ("diff.renames", "false"),
            ("diff.renames", "copies"),
            ("diff.relative", "true"),
            ("diff.interHunkContext", "50"),
            ("diff.context", "5"),
            ("diff.submodule", "log"),
            ("diff.external", "true"),
            ("diff.algorithm", "histogram"),
            ("diff.renameLimit", "1"),
            ("diff.indentHeuristic", "false"),
            ("core.quotePath", "false"),
            ("color.ui", "always"),
        ] {
            repo.run(&["config", key, value]);
            assert_eq!(live.diff(None).as_ref(), Ok(&plain), "{key}={value}");
            repo.run(&["config", "--unset", key]);
        }

        // An attribute's algorithm, which wins over a configured one.
        repo.run(&["config", "diff.other.algorithm", "histogram"]);
        repo.write(".git/info/attributes", "*.ts diff=other\n");
        assert_eq!(live.diff(None).as_ref(), Ok(&plain));

        // A conversion that hides the change is not asked.
        repo.run(&["config", "diff.hides.textconv", "true"]);
        repo.write(".git/info/attributes", "*.ts diff=hides\n");
        assert_eq!(live.diff(None).as_ref(), Ok(&plain));

        // Marked `-diff`, a file is said to change and not where.
        repo.write(".git/info/attributes", "*.ts -diff\n");
        let unsaid = live.diff(None).unwrap();
        assert_eq!(unsaid.touched.len(), plain.touched.len());
        assert!(plain.touched.keys().all(|file| unsaid.touches(file)));
        assert_eq!(unsaid.touched["kept.ts"], [Hunk::WHOLE]);
    }

    #[test]
    fn it_sees_a_submodule_a_file_replaced_whatever_git_is_told_to_ignore() {
        let repo = Repo::new();
        let names = ["gone.ts", "left"];
        for name in names {
            repo.run(&["init", "-q", name]);
            repo.run(&["-C", name, "commit", "-q", "--allow-empty", "-m", "module"]);
        }
        let modules = |ignore: &str| {
            names
                .map(|name| {
                    format!("[submodule \"{name}\"]\n\tpath = {name}\n\turl = ./{name}\n{ignore}")
                })
                .concat()
        };
        repo.write(".gitmodules", &modules(""));
        repo.commit("modules");
        std::fs::remove_dir_all(repo.0.path().join("gone.ts")).unwrap();
        repo.write("gone.ts", "throw 1;\n");
        // Untracked files alone are no change to the submodule that holds them.
        repo.write("left/new.ts", "x\n");

        let live = GitLive::new(&repo.root());
        let sees_it = |set: &str| {
            let diff = live.diff(None).unwrap();
            assert_eq!(diff.touched.len(), 1, "{set}");
            assert_eq!(
                diff.touched.get("gone.ts"),
                Some(&vec![Hunk { start: 1, end: 1 }]),
                "{set}"
            );
            assert!(diff.deleted.is_empty() && diff.added.is_empty(), "{set}");
        };
        sees_it("nothing");
        for (key, value) in [
            ("diff.ignoreSubmodules", "all"),
            ("diff.ignoreSubmodules", "none"),
            ("submodule.gone.ts.ignore", "all"),
        ] {
            repo.run(&["config", key, value]);
            sees_it(key);
            repo.run(&["config", "--unset", key]);
        }
        repo.write(".gitmodules", &modules("\tignore = all\n"));
        repo.run(&["commit", "-q", "-m", "ignored", ".gitmodules"]);
        sees_it(".gitmodules");
    }

    #[test]
    fn it_reads_one_log_whatever_git_is_set_to() {
        let repo = Repo::new();
        repo.write("ledgers/x.json", "{}\n");
        repo.commit("first");
        repo.write("ledgers/a.json", "{\"a\":\"moved whole\"}\n");
        repo.write("ledgers/b.json", "{}\n");
        repo.commit("café");
        repo.run(&["mv", "ledgers/a.json", "ledgers/c.json"]);
        repo.write("ledgers/x.json", "{\"x\":2}\n");
        repo.run(&["add", "-A"]);
        let order = repo.0.path().join("order");
        std::fs::write(&order, "ledgers/x.json\n").unwrap();

        // The last commit is signed with a key made for the test, so that `log.showSignature` has
        // a signature to show. Where that cannot be done (no ssh-keygen, or a git older than 2.34,
        // which signs with no ssh key) the commit is left unsigned and that setting is read over a
        // log with no signature in it.
        let keys = tempfile::tempdir().unwrap();
        let key = keys.path().join("key");
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
            .arg(&key)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        let signed = made && {
            let signers = keys.path().join("allowed");
            let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
            std::fs::write(&signers, format!("me@example.com {}\n", public.trim())).unwrap();
            repo.run(&["config", "gpg.format", "ssh"]);
            repo.run(&["config", "user.signingkey", &key.to_string_lossy()]);
            let signers = signers.to_string_lossy();
            repo.run(&["config", "gpg.ssh.allowedSignersFile", &signers]);
            git(&repo.root())
                .args(["-c", "user.name=me", "-c", "user.email=me@example.com"])
                .args(["commit", "-q", "-S", "-m", "signed"])
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        if signed {
            assert_eq!(repo.run(&["log", "-1", "--format=%G?"]), "G");
        } else {
            repo.run(&["commit", "-q", "-m", "signed"]);
        }

        let live = GitLive::new(&repo.root());
        let plain = live
            .commits_touching(&["ledgers".to_owned()], None)
            .unwrap();
        let read: Vec<_> = plain
            .iter()
            .map(|one| (one.subject.as_str(), one.files.join(" ")))
            .collect();
        assert_eq!(
            read,
            [
                ("first", "ledgers/x.json".to_owned()),
                ("café", "ledgers/a.json ledgers/b.json".to_owned()),
                ("signed", "ledgers/c.json ledgers/x.json".to_owned()),
            ]
        );
        for (key, value) in [
            ("log.showRoot", "false"),
            ("log.showSignature", "true"),
            ("i18n.logOutputEncoding", "ISO-8859-1"),
            ("diff.renames", "false"),
            ("diff.orderFile", &order.to_string_lossy()),
        ] {
            repo.run(&["config", key, value]);
            let read = live.commits_touching(&["ledgers".to_owned()], None);
            assert_eq!(read.as_ref(), Ok(&plain), "{key}={value}");
            repo.run(&["config", "--unset", key]);
        }
    }

    #[test]
    fn it_names_a_path_as_it_is_in_the_log_and_in_a_tree() {
        let repo = Repo::new();
        for name in NAMES {
            repo.write(&format!("odd/{name}"), "x\n");
        }
        let commit = repo.commit("odd");
        let live = GitLive::new(&repo.root());
        let log = live.commits_touching(&["odd".to_owned()], None).unwrap();
        let listed = live.tree_at(&commit).list("odd");
        assert_eq!((log[0].files.len(), listed.len()), (7, 7));
        for name in NAMES {
            assert!(log[0].files.contains(&format!("odd/{name}")));
            assert!(listed.contains(&name.to_owned()));
        }
    }

    #[test]
    fn a_path_that_is_not_utf8_has_the_name_a_walk_gives_it() {
        use std::io::Write as _;

        let repo = Repo::new();
        repo.write("a.ts", "1\n");
        repo.commit("one");
        let blob = repo.run(&["rev-parse", "HEAD:a.ts"]);
        // Put in the index, since not every file system can hold it.
        let mut index = git(&repo.root())
            .args(["update-index", "--index-info"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let entry = [format!("100644 {blob}\t").as_bytes(), b"\xe9\n"].concat();
        index.stdin.take().unwrap().write_all(&entry).unwrap();
        assert!(index.wait().unwrap().success());
        repo.run(&["commit", "-q", "-m", "latin-1"]);

        let diff = GitLive::new(&repo.root()).diff(None).unwrap();
        assert_eq!(diff.deleted, ["\u{fffd}"]);
    }

    #[test]
    fn a_materialized_tree_is_the_commits_and_is_gone_when_dropped() {
        let repo = Repo::new();
        let live = GitLive::new(&repo.root());
        repo.write("src/a.ts", "1\n");
        repo.write(".gitignore", "node_modules\n");
        repo.write("node_modules/dep/index.js", "kept");
        let first = repo.commit("one");
        repo.write("src/a.ts", "2\n");

        let tree = live.materialize(&first).unwrap();
        let root = PathBuf::from(&tree.root);
        let text = |at: &str| std::fs::read_to_string(root.join(at)).unwrap();
        assert_eq!(text("src/a.ts"), "1\n");
        assert_eq!(text("node_modules/dep/index.js"), "kept");
        drop(tree);
        assert!(!root.exists());
        // The link went, and not what it named.
        assert!(repo.0.path().join("node_modules/dep/index.js").exists());
        assert!(live.materialize(&"0".repeat(40)).is_err());
    }

    /// A repository whose manifest's folder is `FOLDER`, beside one its name matches as a glob.
    const FOLDER: &str = "a b/[x]*é";
    const BESIDE: &str = "a b/xyé";

    fn below() -> (Repo, GitLive, String) {
        let repo = Repo::new();
        repo.write(".gitignore", "node_modules\n");
        repo.write("tsconfig.base.json", "{}");
        repo.write("lib/in.ts", "in\n");
        for folder in [FOLDER, BESIDE] {
            repo.write(&format!("{folder}/src/a.ts"), "1\n2\n");
            repo.write(&format!("{folder}/src/out.ts"), "out\n");
        }
        let first = repo.commit("one");
        let live = GitLive::new(&repo.0.path().join(FOLDER).to_string_lossy());
        (repo, live, first)
    }

    #[test]
    fn below_the_top_a_diff_is_the_folders_alone() {
        let (repo, live, _) = below();
        for folder in [FOLDER, BESIDE, "."] {
            repo.write(&format!("{folder}/src/a.ts"), "1\n3\n");
            repo.write(&format!("{folder}/src/new.ts"), "");
        }
        repo.run(&["add", "src"]);
        repo.run(&["mv", "lib/in.ts", &format!("{FOLDER}/src/in.ts")]);
        repo.run(&["mv", &format!("{FOLDER}/src/out.ts"), "lib/out.ts"]);

        let plain = live.diff(None).unwrap();
        let mut touched: Vec<&str> = plain.touched.keys().map(String::as_str).collect();
        touched.sort_unstable();
        assert_eq!(touched, ["src/a.ts", "src/in.ts", "src/new.ts"]);
        assert_eq!(plain.touched["src/a.ts"], [Hunk { start: 2, end: 2 }]);
        assert_eq!(plain.added, ["src/in.ts", "src/new.ts"]);
        assert_eq!(plain.deleted, ["src/out.ts"]);
        assert_eq!(live.diff(Some("main")).unwrap().touched, plain.touched);
        for value in ["true", "false"] {
            repo.run(&["config", "diff.relative", value]);
            assert_eq!(live.diff(None).unwrap(), plain, "diff.relative={value}");
        }
    }

    #[test]
    fn below_the_top_a_tree_and_the_log_are_the_folders() {
        let (repo, live, first) = below();
        repo.write(&format!("{BESIDE}/src/a.ts"), "beside\n");
        repo.commit("beside");
        repo.write(&format!("{FOLDER}/src/a.ts"), "3\n");
        repo.commit("two");

        let tree = live.tree_at(&first);
        assert_eq!(tree.read_text("src/a.ts").as_deref(), Ok("1\n2\n"));
        assert!(tree.exists("src") && !tree.exists("lib/in.ts"));
        assert_eq!(tree.list("src"), ["a.ts", "out.ts"]);
        assert_eq!(tree.list(""), ["src"]);

        let log = live.commits_touching(&["src/a.ts".to_owned()], None);
        let log: Vec<(String, Vec<String>)> = log
            .unwrap()
            .into_iter()
            .map(|one| (one.subject, one.files))
            .collect();
        let files = vec!["src/a.ts".to_owned()];
        assert_eq!(
            log,
            [("one".to_owned(), files.clone()), ("two".to_owned(), files)]
        );
    }

    #[test]
    fn below_the_top_a_materialized_tree_holds_what_is_above_the_folder() {
        let (repo, live, first) = below();
        repo.write("node_modules/hoisted/index.js", "top");
        repo.write("a b/node_modules/between/index.js", "between");
        repo.write(&format!("{FOLDER}/node_modules/own/index.js"), "own");

        let tree = live.materialize(&first).unwrap();
        let root = PathBuf::from(&tree.root);
        assert!(root.ends_with(FOLDER) && !tree.root.ends_with('/'));
        for at in [
            "src/a.ts",
            "node_modules/own/index.js",
            "../node_modules/between/index.js",
            "../../node_modules/hoisted/index.js",
            "../../tsconfig.base.json",
            "../../.git",
        ] {
            assert!(root.join(at).exists(), "{at}");
        }
        drop(tree);
        assert!(!root.exists());
        assert!(repo.0.path().join("node_modules/hoisted/index.js").exists());

        // One that is committed is the commit's.
        repo.write("a b/node_modules/between/index.js", "committed");
        repo.run(&["add", "-f", "a b/node_modules"]);
        let second = repo.commit("installed");
        repo.write("a b/node_modules/between/index.js", "since");
        let tree = live.materialize(&second).unwrap();
        let between = Path::new(&tree.root).join("../node_modules/between/index.js");
        assert_eq!(std::fs::read_to_string(between).unwrap(), "committed");
    }

    #[test]
    fn a_materialized_tree_holds_the_gitignore_files_an_archive_leaves_out() {
        let (repo, live, _) = below();
        repo.write(
            ".gitattributes",
            ".gitignore export-ignore\nlib export-ignore\n",
        );
        repo.write(".gitignore", "top.js\n");
        repo.write("lib/.gitignore", "gone.js\n");
        repo.write(&format!("{FOLDER}/src/.gitignore"), "own.js\n");
        let second = repo.commit("ignores");
        repo.write(".gitignore", "since.js\n");

        let tree = live.materialize(&second).unwrap();
        let read = |at: &str| std::fs::read_to_string(Path::new(&tree.root).join(at));
        assert_eq!(read("../../.gitignore").unwrap(), "top.js\n");
        assert_eq!(read("src/.gitignore").unwrap(), "own.js\n");
        assert!(read("../../lib/.gitignore").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_was_not_there_is_empty_and_one_that_was_a_link_is_refused() {
        let repo = Repo::new();
        let outside = tempfile::tempdir().unwrap();
        repo.write("a.ts", "1\n");
        let none = repo.commit("none");
        std::os::unix::fs::symlink(outside.path(), repo.0.path().join("app")).unwrap();
        let link = repo.commit("link");
        std::fs::remove_file(repo.0.path().join("app")).unwrap();
        repo.write("app/web/a.ts", "1\n");
        repo.write("app/node_modules/dep/index.js", "");
        repo.commit("folder");

        let live = GitLive::new(&repo.0.path().join("app/web").to_string_lossy());
        let tree = live.materialize(&none).unwrap();
        assert_eq!(std::fs::read_dir(&tree.root).unwrap().count(), 0);
        let refused = live.materialize(&link).map(|tree| tree.root);
        assert!(refused.unwrap_err().to_string().contains("a symbolic link"));
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn below_the_top_only_the_folders_own_filters_run() {
        let (repo, live, _) = below();
        let attributes = "*.bin filter=my.big\n*.dat filter=stream\n";
        repo.write(".gitattributes", attributes);
        repo.write("media/a.bin", "pointer\n");
        repo.write("media/a.dat", "pointer\n");
        repo.write(&format!("{FOLDER}/in.bin"), "pointer\n");
        let filtered = repo.commit("filtered");
        // Each fails on a file outside, and the first answers for one inside.
        let smudge = r#"case %f in media/*) exit 1;; esac; sed "s/^/real /""#;
        for (key, value) in [
            ("filter.my.big.smudge", smudge),
            ("filter.my.big.required", "true"),
            ("filter.stream.process", "false"),
            ("filter.stream.required", "true"),
        ] {
            repo.run(&["config", key, value]);
        }
        let tree = live.materialize(&filtered).unwrap();
        let text = |at: &str| std::fs::read_to_string(Path::new(&tree.root).join(at)).unwrap();
        assert_eq!(text("in.bin"), "real pointer\n");
        assert_eq!(text("../../media/a.bin"), "pointer\n");

        repo.run(&["config", "filter.my.big.smudge", "false"]);
        // git's own reason, which names the file and the filter, is not in it (#320).
        let refused = live.materialize(&filtered).map(|tree| tree.root);
        assert_eq!(
            refused.unwrap_err().to_string(),
            format!("`git archive {filtered}` failed")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_folders_filters_run_wherever_they_are_named() {
        let (repo, live, _) = below();
        let own = format!("{FOLDER}/.gitattributes");
        let layers = [
            ("own.txt", own.as_str(), "own.txt"),
            ("top.txt", ".gitattributes", "a?b/*/top.txt"),
            ("info.txt", ".git/info/attributes", "a?b/*/info.txt"),
        ];
        for (file, attributes, pattern) in layers {
            repo.write(attributes, &format!("{pattern} filter=up\n"));
            repo.write(&format!("{FOLDER}/{file}"), "pointer\n");
        }
        let filtered = repo.commit("filtered");
        repo.run(&["config", "filter.up.smudge", "sed s/pointer/real/"]);
        let tree = live.materialize(&filtered).unwrap();
        for (file, ..) in layers {
            let text = std::fs::read_to_string(Path::new(&tree.root).join(file)).unwrap();
            assert_eq!(text, "real\n", "{file}");
        }

        // A folder newer than the commit has no files for a filter to run on.
        repo.write("newer/app/a.ts", "");
        let newer = GitLive::new(&repo.0.path().join("newer/app").to_string_lossy());
        let tree = newer.materialize(&filtered).unwrap();
        assert_eq!(std::fs::read_dir(&tree.root).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_committed_link_out_of_the_tree_leads_where_it_does_from_the_checkout() {
        use std::os::unix::fs::symlink;

        let (repo, live, _) = below();
        let shared = tempfile::tempdir().unwrap();
        std::fs::create_dir(shared.path().join("dep")).unwrap();
        let name = shared.path().file_name().unwrap();
        let top = repo.0.path();
        symlink(Path::new("..").join(name), top.join("node_modules")).unwrap();
        // Nothing is behind this one, there or here.
        symlink("../nowhere", top.join("a b/node_modules")).unwrap();
        let own = format!("{FOLDER}/node_modules");
        symlink(Path::new("../../..").join(name), top.join(&own)).unwrap();
        let literal = format!(":(literal){own}");
        repo.run(&["add", "-f", "node_modules", "a b/node_modules", &literal]);
        let linked = repo.commit("linked");
        // With one set up, the folder's files are laid out twice.
        repo.run(&["config", "filter.any.smudge", "cat"]);
        for (live, up) in [(live, "../.."), (GitLive::new(&repo.root()), ".")] {
            let tree = live.materialize(&linked).unwrap();
            let root = Path::new(&tree.root).join(up);
            assert!(root.join("node_modules/dep").is_dir());
            assert!(Path::new(&tree.root).join("node_modules/dep").is_dir());
            let nowhere = std::fs::read_link(root.join("a b/node_modules")).unwrap();
            assert_eq!(nowhere, Path::new("../nowhere"));
        }
    }

    /// #244: a workspace package is a link back into the repository, and the base tree's copy of
    /// it is what an import of it resolved to there.
    #[test]
    #[cfg(unix)]
    fn a_workspace_packages_link_leads_into_the_tree_in_every_node_modules() {
        use std::os::unix::fs::symlink;

        let (repo, live, _) = below();
        repo.write("lib/index.ts", "base\n");
        let manifest = r#"{ "name": "@x/lib", "main": "./src/index.js", "types": "./dist/index.d.ts",
            "exports": { ".": "./out.js", "./*": "./dist/*.js", "./up": "../escape.js" } }"#;
        repo.write("lib/package.json", manifest);
        repo.write("lib/src/index.ts", "source\n");
        repo.write("lib/.gitignore", "dist\nout.js\nout.d.ts\nsrc/*.js\n");
        repo.write(".gitignore", "node_modules\ntypes\n");
        let root_manifest = r#"{ "name": "root", "types": "./types/root.d.ts" }"#;
        repo.write("package.json", root_manifest);
        let lib = repo.commit("lib");
        repo.write("lib/index.ts", "head\n");
        // Built, so ignored: the commit has none of it.
        repo.write("lib/dist/index.d.ts", "built\n");
        repo.write("lib/dist/other.js", "not named\n");
        repo.write("lib/out.js", "out\n");
        repo.write("lib/out.d.ts", "out types\n");
        repo.write("lib/src/index.js", "emitted\n");
        repo.write("escape.js", "outside the package\n");
        repo.write("types/root.d.ts", "root types\n");
        repo.write("new/package.json", r#"{ "name": "@x/new" }"#);
        repo.write("node_modules/dep/index.js", "dep");
        repo.write("node_modules/.pnpm/foo@1/node_modules/foo/index.js", "foo");
        let top = repo.0.path().canonicalize().unwrap();
        symlink(".pnpm/foo@1/node_modules/foo", top.join("node_modules/foo")).unwrap();
        std::fs::create_dir(top.join("node_modules/@x")).unwrap();
        symlink("../../lib", top.join("node_modules/@x/lib")).unwrap();
        symlink("../../new", top.join("node_modules/@x/new")).unwrap();
        // The workspace's own root package.
        symlink("..", top.join("node_modules/root")).unwrap();
        // pnpm links a package's own dependencies in its own node_modules.
        for folder in [FOLDER, BESIDE] {
            std::fs::create_dir_all(top.join(folder).join("node_modules/@x")).unwrap();
            let at = top.join(folder).join("node_modules/@x/lib");
            symlink("../../../../lib", at).unwrap();
        }
        for (live, up) in [(live, "../.."), (GitLive::new(&repo.root()), ".")] {
            let tree = live.materialize(&lib).unwrap();
            let root = Path::new(&tree.root).join(up).canonicalize().unwrap();
            let real = |at: &str| root.join(at).canonicalize().unwrap();
            let read = |at: &str| std::fs::read_to_string(root.join(at)).unwrap();
            for modules in ["", FOLDER, BESIDE] {
                let index = Path::new(modules).join("node_modules/@x/lib/index.ts");
                let index = index.to_string_lossy();
                assert_eq!(real(&index), root.join("lib/index.ts"));
                assert_eq!(read(&index), "base\n");
            }
            // Each file its entry fields name that git does not track is put in, in the tree,
            // under a folder git tracks too; the root's as well.
            let types = real("node_modules/@x/lib/dist/index.d.ts");
            assert_eq!(types, root.join("lib/dist/index.d.ts"));
            for (file, text) in [
                ("lib/dist/index.d.ts", "built\n"),
                ("lib/out.js", "out\n"),
                ("lib/out.d.ts", "out types\n"),
                ("lib/src/index.js", "emitted\n"),
                ("types/root.d.ts", "root types\n"),
            ] {
                assert_eq!(read(file), text, "{file}");
            }
            // A wildcard names nothing that can be listed, and nothing leaves the package.
            assert!(!root.join("lib/dist/other.js").exists());
            assert!(!root.join("escape.js").exists());
            assert_eq!(
                real("node_modules/root/package.json"),
                root.join("package.json")
            );
            // New since the commit: it leads where it does from the checkout.
            let new = real("node_modules/@x/new/package.json");
            assert_eq!(new, top.join("new/package.json"));
            assert_eq!(read("node_modules/dep/index.js"), "dep");
            let pnpm = top.join("node_modules/.pnpm/foo@1/node_modules/foo/index.js");
            assert_eq!(real("node_modules/foo/index.js"), pnpm);
            // Copied, not linked: what is written in the tree is not the checkout's.
            std::fs::write(root.join("lib/dist/index.d.ts"), "rewritten in the tree\n").unwrap();
            drop(tree);
            let built = std::fs::read_to_string(top.join("lib/dist/index.d.ts"));
            assert_eq!(built.unwrap(), "built\n");
        }
        let head = std::fs::read_to_string(top.join("node_modules/@x/lib/index.ts"));
        assert_eq!(head.unwrap(), "head\n");
    }

    #[test]
    #[cfg(unix)]
    fn a_package_the_commit_does_not_hold_as_the_same_package_leads_to_the_checkout() {
        use std::os::unix::fs::symlink;

        let (repo, _, _) = below();
        // Another package where this one is now, and one whose manifest git does not track.
        repo.write("packages/a/package.json", r#"{ "name": "@x/a" }"#);
        repo.write("gen/index.ts", "tracked\n");
        repo.write("gen/.gitignore", "package.json\n");
        repo.write("lib/index.ts", "base\n");
        let packages = repo.commit("packages");
        repo.write("packages/a/package.json", r#"{ "name": "@x/b" }"#);
        repo.write("gen/package.json", r#"{ "name": "@x/gen" }"#);
        repo.run(&["mv", "lib", "libs"]);
        let top = repo.0.path().canonicalize().unwrap();
        std::fs::create_dir_all(top.join("node_modules/@x")).unwrap();
        symlink("../../packages/a", top.join("node_modules/@x/b")).unwrap();
        symlink("../../gen", top.join("node_modules/@x/gen")).unwrap();
        symlink("../../libs", top.join("node_modules/@x/lib")).unwrap();
        let tree = GitLive::new(&repo.root()).materialize(&packages).unwrap();
        let real = |at: &str| Path::new(&tree.root).join(at).canonicalize().unwrap();
        let b = real("node_modules/@x/b/package.json");
        assert_eq!(b, top.join("packages/a/package.json"));
        assert_eq!(
            real("node_modules/@x/gen/index.ts"),
            top.join("gen/index.ts")
        );
        assert_eq!(
            real("node_modules/@x/lib/index.ts"),
            top.join("libs/index.ts")
        );
    }

    #[test]
    #[cfg(unix)]
    fn what_cannot_be_read_entry_by_entry_is_linked_whole() {
        use std::os::unix::fs::PermissionsExt;

        let (repo, _, first) = below();
        repo.write("node_modules/@y/z/index.js", "z");
        repo.write("node_modules/dep/index.js", "dep");
        let top = repo.0.path().canonicalize().unwrap();
        let scope = top.join("node_modules/@y");
        let mode = |bits| std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(bits));
        mode(0o000).unwrap();
        let tree = GitLive::new(&repo.root()).materialize(&first);
        mode(0o755).unwrap();
        let tree = tree.unwrap();
        let root = Path::new(&tree.root);
        assert_eq!(
            std::fs::read_link(root.join("node_modules/@y")).unwrap(),
            scope
        );
        let dep = std::fs::read_to_string(root.join("node_modules/dep/index.js"));
        assert_eq!(dep.unwrap(), "dep");
    }

    #[test]
    #[cfg(unix)]
    fn what_a_resolver_tries_for_an_entry_point_with_no_extension_or_a_folder_is_put_in() {
        use std::os::unix::fs::symlink;

        let (repo, _, _) = below();
        repo.write(
            "lib/package.json",
            r#"{ "name": "@x/lib", "main": "./dist/index" }"#,
        );
        repo.write("lib/.gitignore", "dist\n");
        repo.write(
            "folder/package.json",
            r#"{ "name": "@x/folder", "main": "./build" }"#,
        );
        repo.write("folder/.gitignore", "build\n");
        repo.write("bare/package.json", r#"{ "name": "@x/bare" }"#);
        repo.write("bare/.gitignore", "index.js\n");
        let packages = repo.commit("packages");
        repo.write("lib/dist/index.js", "built\n");
        repo.write("lib/dist/index.d.ts", "built types\n");
        repo.write("folder/build/index.js", "folder\n");
        repo.write("bare/index.js", "bare\n");
        let top = repo.0.path().canonicalize().unwrap();
        std::fs::create_dir_all(top.join("node_modules/@x")).unwrap();
        for name in ["lib", "folder", "bare"] {
            let at = top.join("node_modules/@x").join(name);
            symlink(Path::new("../..").join(name), at).unwrap();
        }
        let tree = GitLive::new(&repo.root()).materialize(&packages).unwrap();
        for (file, text) in [
            ("lib/dist/index.js", "built\n"),
            ("lib/dist/index.d.ts", "built types\n"),
            ("folder/build/index.js", "folder\n"),
            ("bare/index.js", "bare\n"),
        ] {
            let read = std::fs::read_to_string(Path::new(&tree.root).join(file));
            assert_eq!(read.unwrap(), text, "{file}");
        }
    }
}
