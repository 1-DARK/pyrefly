/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Fast path for conventional, isolated CPython virtual environments on Linux.

use std::env;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;

use pyrefly_python::sys_info::PythonPlatform;
use pyrefly_python::sys_info::PythonVersion;
use pyrefly_util::absolutize::Absolutize as _;
use serde_json::Value;

use crate::environment::environment::PythonEnvironment;
use crate::environment::interpreter_query::editable_paths;

/// Return the files that prevented static discovery, if it could not complete.
pub(super) fn discover(interpreter: &Path) -> Result<PythonEnvironment, Vec<PathBuf>> {
    if [
        "PYTHONHOME",
        "PYTHONPATH",
        "PYTHONPLATLIBDIR",
        "_PYTHON_SYSCONFIGDATA_NAME",
        "_PYTHON_SYSCONFIGDATA_PATH",
    ]
    .iter()
    .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
    {
        return Err(Vec::new());
    }
    let mut fallback_pth_files = Vec::new();
    read_venv(&interpreter.absolutize(), &mut fallback_pth_files).ok_or(fallback_pth_files)
}

fn read_venv(
    interpreter: &Path,
    fallback_pth_files: &mut Vec<PathBuf>,
) -> Option<PythonEnvironment> {
    let bin = interpreter.parent()?;
    let root = bin.parent()?;
    if !bin.ends_with("bin") || bin.join("pyvenv.cfg").exists() {
        return None;
    }
    let cfg = fs::read_to_string(root.join("pyvenv.cfg")).ok()?;
    let value = |name: &str| {
        cfg.lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
            .next_back()
    };
    // System packages, environment overlays, and other Python implementations can
    // have different startup paths even when a pyvenv.cfg is present.
    if !value("include-system-site-packages")?.eq_ignore_ascii_case("false")
        || value("extends-environment").is_some()
        || value("implementation").is_some_and(|name| !name.eq_ignore_ascii_case("cpython"))
    {
        return None;
    }
    // uv records only `major.minor` for a venv built on its minor-version link, so that a
    // patch upgrade of the link doesn't make the file stale.
    let mut version = value("version")
        .or_else(|| value("version_info"))?
        .split('.');
    let (major, minor): (u32, u32) = (version.next()?.parse().ok()?, version.next()?.parse().ok()?);
    let cfg_micro: Option<u32> = version.next().map(str::parse).transpose().ok()?;
    if major != 3 || version.next().is_some() {
        return None;
    }
    let lib_version = format!("python{major}.{minor}");
    let home = Path::new(value("home")?);
    if !home.is_absolute() {
        return None;
    }
    let home = home.canonicalize().ok()?;
    let base_python = interpreter.canonicalize().ok()?;
    if !home.ends_with("bin")
        || base_python.parent()? != home
        || base_python.file_name()? != lib_version.as_str()
    {
        return None;
    }
    // Don't mistake a shim or an environment-manager launcher for CPython.
    let mut exe = fs::File::open(&base_python).ok()?;
    let stat = exe.metadata().ok()?;
    let mut magic = [0; 4];
    if !stat.is_file() || stat.permissions().mode() & 0o111 == 0 {
        return None;
    }
    exe.read_exact(&mut magic).ok()?;
    if &magic != b"\x7fELF" {
        return None;
    }
    let base = home.parent()?;
    // The base installation's header gives the exact patch version, even if the base was
    // upgraded in place after the venv was created.
    let patchlevel = base.join("include").join(&lib_version).join("patchlevel.h");
    let micro = match patch_version(&patchlevel) {
        Some(header) if header.0 == major && header.1 == minor => header.2,
        Some(_) => return None,
        None => cfg_micro?,
    };
    let mut stdlibs = ["lib", "lib64"].into_iter().filter_map(|lib| {
        let stdlib = base.join(lib).join(&lib_version);
        stdlib.join("os.py").is_file().then_some((lib, stdlib))
    });
    let (platlib, stdlib) = stdlibs.next()?;
    // A multi-version distribution may also inject prefix-wide search paths.
    for entry in fs::read_dir(base.join(platlib)).ok()? {
        let entry = entry.ok()?;
        if entry.file_name() != lib_version.as_str()
            && entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b"python3.")
            && entry.path().join("os.py").is_file()
        {
            return None;
        }
    }
    if stdlibs.next().is_some()
        || base
            .join(platlib)
            .join(format!("python{major}{minor}.zip"))
            .exists()
        || has_sitecustomize(&stdlib)?
        || has_sitecustomize(&stdlib.join("lib-dynload"))?
    {
        return None;
    }

    let mut paths = Vec::new();
    for lib in [platlib, "lib"]
        .into_iter()
        .take(if platlib == "lib" { 1 } else { 2 })
    {
        let site_packages = root.join(lib).join(&lib_version).join("site-packages");
        if !site_packages.is_dir() {
            continue;
        }
        add_site_packages(&site_packages, &mut paths, fallback_pth_files)?;
    }
    if paths.is_empty() || !fallback_pth_files.is_empty() {
        return None;
    }
    // Match the query's filtering of sys.path. Metadata is still read from the
    // unfiltered path list, as it is when Python supplies the paths.
    let (distribution_urls, pyrefly_version) = installed_metadata(&paths)?;
    paths.retain(|path| {
        path != &stdlib
            && !path
                .as_os_str()
                .as_encoded_bytes()
                .ends_with(b"/lib-dynload")
    });
    Some(PythonEnvironment {
        python_platform: Some(PythonPlatform::linux()),
        python_version: Some(PythonVersion::new(major, minor, micro)),
        site_package_path: Some(Vec::new()),
        interpreter_editable_path: editable_paths(&distribution_urls, &paths),
        interpreter_site_package_path: paths,
        interpreter_stdlib_path: vec![stdlib],
        interpreter_pyrefly_version: pyrefly_version,
    })
}

/// Read `(major, minor, micro)` from a CPython `patchlevel.h`.
fn patch_version(header: &Path) -> Option<(u32, u32, u32)> {
    let header = fs::read_to_string(header).ok()?;
    let define = |name: &str| {
        header.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("#define") && words.next() == Some(name))
                .then(|| words.next()?.parse().ok())
                .flatten()
        })
    };
    Some((
        define("PY_MAJOR_VERSION")?,
        define("PY_MINOR_VERSION")?,
        define("PY_MICRO_VERSION")?,
    ))
}

/// Read literal paths in `site` order. Never partially apply an executable hook:
/// Python must compute the complete path, including any changes to precedence.
/// See https://pyrefly.org/en/docs/configuration/#path-configuration-files.
fn add_site_packages(
    site: &Path,
    paths: &mut Vec<PathBuf>,
    fallback_pth_files: &mut Vec<PathBuf>,
) -> Option<()> {
    if has_sitecustomize(site)? {
        return None;
    }
    if !paths.iter().any(|path| path == site) {
        paths.push(site.to_path_buf());
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(site).ok()? {
        let name = entry.ok()?.file_name();
        let name_bytes = name.as_encoded_bytes();
        if name_bytes.starts_with(b".") {
            continue;
        }
        if name_bytes.ends_with(b".start") {
            return None;
        }
        if name_bytes.ends_with(b".pth") {
            files.push(name);
        }
    }
    files.sort_unstable();
    for file in files {
        let file = site.join(file);
        if add_pth_paths(site, &file, paths).is_none() {
            // Some distributions expose the same site directory via both lib and lib64.
            let file = file.canonicalize().unwrap_or(file);
            if !fallback_pth_files.contains(&file) {
                fallback_pth_files.push(file);
            }
        }
    }
    Some(())
}

fn add_pth_paths(site: &Path, file: &Path, paths: &mut Vec<PathBuf>) -> Option<()> {
    let mut contents = fs::read_to_string(file).ok()?;
    if !contents.is_ascii() {
        return None; // Let Python apply its version- and locale-dependent decoding.
    }
    // Text-mode input in Python normalizes lone CR as well as CRLF.
    if contents.contains('\r') {
        contents = contents.replace("\r\n", "\n").replace('\r', "\n");
    }
    if contents
        .bytes()
        .any(|b| b.is_ascii_control() && !matches!(b, b'\t' | b'\n'))
    {
        return None;
    }
    for line in contents.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if line.starts_with("import ") || line.starts_with("import\t") {
            if edits_search_path(line) {
                return None;
            }
            continue;
        }
        let path = Path::new(line.trim_end()).absolutize_from(site);
        if paths.contains(&path) || !path.try_exists().ok()? {
            continue;
        }
        // Archives and other non-directory paths can supply startup hooks too.
        if !path.is_dir() || has_sitecustomize(&path)? {
            return None;
        }
        paths.push(path);
    }
    Some(())
}

/// Whether an executable `.pth` line visibly edits the search path, by naming `sys.path` or
/// one of the `site` functions that add to it. Startup hooks that change the search path do
/// so in the line itself, while the other common hooks (import hooks for coverage,
/// `distutils`, editable installs and namespace packages) leave `sys.path` unchanged, so
/// skipping them gives the search path Python would.
///
/// This is intentionally approximate: a hook can change the search path without naming it,
/// for example in a module it imports, in code it runs with `exec` from another file, or
/// through an alias of `sys`. Disk discovery then misses the directories that hook adds.
/// Such hooks are rare in real environments, so the fast path is worth this risk, and
/// `run-python-for-environment` always gives Python's own search path.
fn edits_search_path(line: &str) -> bool {
    let names_sys_path = line.match_indices("sys.path").any(|(i, name)| {
        !line[i + name.len()..].starts_with(|c: char| c == '_' || c.is_ascii_alphanumeric())
    });
    // `site` runs the line with its own functions in scope, so they may appear unqualified.
    names_sys_path
        || ["site.", "addsitedir", "addpackage", "makepath"]
            .iter()
            .any(|name| line.contains(name))
}

fn has_sitecustomize(path: &Path) -> Option<bool> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    for entry in entries {
        let name = entry.ok()?.file_name();
        if name == "sitecustomize" || name.as_encoded_bytes().starts_with(b"sitecustomize.") {
            return Some(true);
        }
    }
    Some(false)
}

fn installed_metadata(paths: &[PathBuf]) -> Option<(Vec<Value>, Option<String>)> {
    let mut distribution_urls = Vec::new();
    let mut pyrefly_version = None;
    for path in paths {
        for entry in fs::read_dir(path).ok()? {
            let entry = entry.ok()?;
            let name = entry.file_name().to_str()?.to_ascii_lowercase();
            let info = if name.ends_with(".dist-info") {
                "METADATA"
            } else if name.ends_with(".egg-info") {
                "PKG-INFO"
            } else {
                continue;
            };
            if pyrefly_version.is_none()
                && name.starts_with("pyrefly-")
                && let Ok(metadata) = fs::read_to_string(entry.path().join(info))
            {
                pyrefly_version = metadata
                    .lines()
                    .find_map(|line| line.strip_prefix("Version:"))
                    .map(|version| version.trim().to_owned());
            }
            if let Ok(contents) = fs::read(entry.path().join("direct_url.json"))
                && let Ok(url) = serde_json::from_slice(&contents)
            {
                distribution_urls.push(url);
            }
        }
    }
    Some((distribution_urls, pyrefly_version))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::tempdir;

    use super::*;
    use crate::environment::environment::EnvironmentDiscovery;

    #[test]
    fn isolated_venv_requires_a_known_base_and_no_path_editing_startup_code() {
        let temp = tempdir().unwrap();
        let base_bin = temp.path().join("base/bin");
        let stdlib = temp.path().join("base/lib/python3.12");
        let venv = temp.path().join("venv.zipline");
        let site = venv.join("lib/python3.12/site-packages");
        for dir in [&base_bin, &stdlib, &venv.join("bin"), &site] {
            fs::create_dir_all(dir).unwrap();
        }
        let base_python = base_bin.join("python3.12");
        fs::write(&base_python, b"\x7fELF").unwrap();
        fs::set_permissions(&base_python, fs::Permissions::from_mode(0o700)).unwrap();
        let python = venv.join("bin/python");
        symlink(&base_python, &python).unwrap();
        fs::write(
            venv.join("pyvenv.cfg"),
            format!(
                "home = {}\nversion = 3.12.7\ninclude-system-site-packages = false\n",
                base_bin.display()
            ),
        )
        .unwrap();

        let mut fallback_pth_files = Vec::new();
        assert!(read_venv(&python, &mut fallback_pth_files).is_none());
        assert!(fallback_pth_files.is_empty());
        fs::write(stdlib.join("os.py"), "").unwrap();
        let env = read_venv(&python, &mut fallback_pth_files).unwrap();
        assert_eq!(
            env.interpreter_site_package_path,
            std::slice::from_ref(&site)
        );
        assert_eq!(env.interpreter_stdlib_path, [stdlib]);
        assert_eq!(env.python_version, Some(PythonVersion::new(3, 12, 7)));

        // A client explicitly requesting a query must not prevent a later client
        // from reading this layout from disk, even when Python could not run.
        if let Ok(expected) = discover(&python) {
            let (_, error) = PythonEnvironment::get_interpreter_env(
                &python,
                EnvironmentDiscovery::QueryInterpreter,
            );
            assert!(error.is_some());
            let (actual, error) =
                PythonEnvironment::get_interpreter_env(&python, EnvironmentDiscovery::PreferDisk);
            assert!(error.is_none(), "{error:?}");
            assert_eq!(actual, expected);
        }

        let startup = site.join("startup.pth");
        fs::write(&startup, "import sys; sys.path.insert(0, 'startup')\n").unwrap();
        assert!(read_venv(&python, &mut fallback_pth_files).is_none());
        assert_eq!(fallback_pth_files, [startup]);
    }

    #[test]
    fn patch_version_comes_from_the_base_installation() {
        let temp = tempdir().unwrap();
        let base_bin = temp.path().join("base/bin");
        let stdlib = temp.path().join("base/lib/python3.12");
        let include = temp.path().join("base/include/python3.12");
        let venv = temp.path().join("venv");
        for dir in [&base_bin, &stdlib, &include, &venv.join("bin")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(venv.join("lib/python3.12/site-packages")).unwrap();
        fs::write(stdlib.join("os.py"), "").unwrap();
        let base_python = base_bin.join("python3.12");
        fs::write(&base_python, b"\x7fELF").unwrap();
        fs::set_permissions(&base_python, fs::Permissions::from_mode(0o700)).unwrap();
        let python = venv.join("bin/python");
        symlink(&base_python, &python).unwrap();
        let version = |cfg_version: &str, header: Option<&str>| {
            let cfg = format!(
                "home = {}\nversion_info = {cfg_version}\n",
                base_bin.display()
            );
            fs::write(
                venv.join("pyvenv.cfg"),
                cfg + "include-system-site-packages = false\n",
            )
            .unwrap();
            let patchlevel = include.join("patchlevel.h");
            match header {
                Some(header) => fs::write(&patchlevel, header).unwrap(),
                None => drop(fs::remove_file(&patchlevel)),
            }
            read_venv(&python, &mut Vec::new()).map(|env| env.python_version.unwrap())
        };
        let header = "#define PY_MAJOR_VERSION 3\n\
                      #define PY_MINOR_VERSION 12\n\
                      #define PY_MICRO_VERSION 9\n";

        assert_eq!(
            version("3.12", Some(header)),
            Some(PythonVersion::new(3, 12, 9))
        );
        // The header is the source of truth when the base was upgraded after the venv was made.
        assert_eq!(
            version("3.12.4", Some(header)),
            Some(PythonVersion::new(3, 12, 9))
        );
        assert_eq!(version("3.12.4", None), Some(PythonVersion::new(3, 12, 4)));
        assert_eq!(version("3.12", None), None);
        assert_eq!(version("3.12", Some(&header.replace("12", "13"))), None);
        assert_eq!(version("3.12.4.final.0", Some(header)), None);
    }

    #[test]
    fn startup_hooks_that_leave_the_search_path_alone_do_not_need_python() {
        let temp = tempdir().unwrap();
        let site = temp.path();
        fs::write(
            site.join("distutils-precedence.pth"),
            "import os; var = 'SETUPTOOLS_USE_DISTUTILS'; enabled = os.environ.get(var, 'local') == 'local'; enabled and __import__('_distutils_hack').add_shim(); \n",
        )
        .unwrap();
        fs::write(
            site.join("__editable__.foo-1.0.pth"),
            "import __editable___foo_1_0_finder; __editable___foo_1_0_finder.install()",
        )
        .unwrap();
        fs::write(
            site.join("foo-nspkg.pth"),
            "import sys, types, os;p = os.path.join(sys._getframe(1).f_locals['sitedir'], *('foo',));importlib = __import__('importlib.util');__import__('importlib.machinery');m = sys.modules.setdefault('foo', importlib.util.module_from_spec(importlib.machinery.PathFinder.find_spec('foo', [os.path.dirname(p)])));m = m or sys.modules.setdefault('foo', types.ModuleType('foo'));mp = (m or []) and m.__dict__.setdefault('__path__',[]);(p not in mp) and mp.append(p)\n",
        )
        .unwrap();
        let mut paths = Vec::new();
        let mut fallback_pth_files = Vec::new();
        add_site_packages(site, &mut paths, &mut fallback_pth_files).unwrap();
        assert_eq!(paths, [site.to_path_buf()]);
        assert!(fallback_pth_files.is_empty());

        for line in [
            "import sys, os, foo; sys.path.insert(0, os.path.join(foo.__path__[0], 'bar'))",
            "import sys; sys.path[:0] = ['foo']",
            "import site; site.addsitedir('foo')",
            "import os; addsitedir('foo')",
            "import sys; sys.path.insert(0, makepath(sitedir, 'foo')[0])",
        ] {
            assert!(edits_search_path(line), "{line}");
        }
        for line in [
            "import foo; foo.install()",
            "import sys; sys.path_hooks.append(foo)",
        ] {
            assert!(!edits_search_path(line), "{line}");
        }
    }

    #[test]
    fn path_files_use_python_order_and_fall_back_for_lines_that_edit_the_path() {
        let temp = tempdir().unwrap();
        let site = temp.path();
        let first = site.join("first");
        let second = site.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::write(site.join("b.pth"), "first\nsecond\n").unwrap();
        fs::write(site.join("a.pth"), "# comment\r\n\rfirst \t\rmissing\r\n").unwrap();
        fs::write(site.join(".hidden.pth"), "import hidden\n").unwrap();
        let mut paths = Vec::new();
        let mut fallback_pth_files = Vec::new();
        add_site_packages(site, &mut paths, &mut fallback_pth_files).unwrap();
        assert_eq!(paths, [site.to_path_buf(), first, second]);
        assert!(fallback_pth_files.is_empty());

        let c = site.join("c.pth");
        let d = site.join("d.pth");
        fs::write(&d, "import\tsite; site.addsitedir('startup')").unwrap();
        fs::write(&c, "import sys; sys.path.append('startup')").unwrap();
        add_site_packages(site, &mut paths, &mut fallback_pth_files).unwrap();
        assert_eq!(fallback_pth_files, [c, d]);
    }
}
