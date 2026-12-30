/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
#[cfg(windows)]
use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;

/// Extension trait to normalize casing of paths.
pub trait NormalizePath<'a> {
    /// Normalize a path.
    ///
    /// - *Windows*: Ensure the drive letter is upper case.
    /// - Others: No-op
    fn normalize(self) -> Cow<'a, Path>;
}

/// Extension trait to normalize paths (see [NormalizePath]).
pub trait NormalizePathOwned {
    fn normalize_owned(self) -> PathBuf;
}

impl<'a> NormalizePath<'a> for &'a Path {
    fn normalize(self) -> Cow<'a, Path> {
        #[cfg(windows)]
        {
            normalize_drive_letter(self)
        }

        #[cfg(not(windows))]
        {
            Cow::Borrowed(self)
        }
    }
}

impl<'a> NormalizePath<'a> for Cow<'a, Path> {
    fn normalize(self) -> Cow<'a, Path> {
        match self {
            Cow::Borrowed(p) => p.normalize(),
            Cow::Owned(p) => Cow::Owned(p.normalize_owned()),
        }
    }
}

impl<'a> NormalizePathOwned for &'a Path {
    fn normalize_owned(self) -> PathBuf {
        NormalizePath::normalize(self).into_owned()
    }
}

impl NormalizePathOwned for PathBuf {
    fn normalize_owned(self) -> PathBuf {
        match NormalizePath::normalize(&*self) {
            Cow::Borrowed(_) => self,
            Cow::Owned(o) => o,
        }
    }
}

/// Uppercase an ASCII Windows drive letter (`c:\...` or `\\?\c:\...`).
#[cfg(windows)]
fn normalize_drive_letter<'a>(path: &'a Path) -> Cow<'a, Path> {
    let bytes = path.as_os_str().as_encoded_bytes();
    let drive_idx = if bytes.len() >= 2 && bytes[0].is_ascii_lowercase() && bytes[1] == b':' {
        0
    } else if bytes.len() >= 6
        && bytes.starts_with(br"\\?\")
        && bytes[4].is_ascii_lowercase()
        && bytes[5] == b':'
    {
        4
    } else {
        return Cow::Borrowed(path);
    };
    let mut path = bytes.to_owned();
    path[drive_idx].make_ascii_uppercase();
    // FIXME: This unsafe could be avoided with OsStr::split_at (unstable).
    // SAFETY: The string stems from as_encoded_bytes with only a single ASCII
    // byte changed, thus it preserves the invariant of OsStr(ing).
    let path = unsafe { OsString::from_encoded_bytes_unchecked(path) };
    Cow::Owned(PathBuf::from(path))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_drive_letter() {
        assert_eq!(
            normalize_drive_letter(Path::new(r"c:\workspace\main.py")).to_str(),
            Some(r"C:\workspace\main.py"),
        );
        assert_eq!(
            normalize_drive_letter(Path::new(r"\\?\z:\workspace\main.py")).to_str(),
            Some(r"\\?\Z:\workspace\main.py"),
        );
        assert!(matches!(
            normalize_drive_letter(Path::new(r"C:\workspace\main.py")),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            normalize_drive_letter(Path::new(r"relative\path.py")),
            Cow::Borrowed(_)
        ));
    }
}
