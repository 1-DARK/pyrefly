/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::sync::Barrier;
use std::thread;

use crate::error::suppress::parse_ignore_comment_at;
use crate::error::suppress::replace_ignore_comment_at;

struct Fixture {
    line: &'static str,
    offset: usize,
    codes: Option<Vec<String>>,
    replacement: &'static str,
}

fn fixtures() -> Vec<Fixture> {
    [
        (
            "# pyrefly: ignore[bad-return, unsupported-operation]",
            Some(vec!["bad-return", "unsupported-operation"]),
            "# pyrefly: ignore[replacement]",
        ),
        (
            "x = 'λ #';  # pyrefly: ignore [ a, , b ] # trailing\r\n",
            Some(vec!["a", "b"]),
            "x = 'λ #';  # pyrefly: ignore[replacement] # trailing\r\n",
        ),
        (
            "# pyrefly: ignore[]",
            Some(vec![]),
            "# pyrefly: ignore[replacement]",
        ),
        ("# ordinary comment", None, "# ordinary comment"),
        (
            "# pyrefly: ignore [x] # pyrefly: ignore[y]\n",
            Some(vec!["x"]),
            "# pyrefly: ignore[replacement] # pyrefly: ignore[y]\n",
        ),
        ("# PYREFLY: ignore[x]", None, "# PYREFLY: ignore[x]"),
    ]
    .into_iter()
    .map(|(line, codes, replacement)| Fixture {
        line,
        offset: line.find("# pyrefly").unwrap_or(0),
        codes: codes.map(|codes| codes.into_iter().map(str::to_owned).collect()),
        replacement,
    })
    .collect()
}

fn check_outputs(cases: &[Fixture]) {
    for case in cases {
        assert_eq!(parse_ignore_comment_at(case.line, case.offset), case.codes);
        assert_eq!(
            replace_ignore_comment_at(case.line, "# pyrefly: ignore[replacement]", case.offset),
            case.replacement,
        );
    }
}

#[test]
fn regex_helpers_preserve_comment_outputs() {
    check_outputs(&fixtures());
}

#[test]
fn regex_helpers_preserve_outputs_across_workers() {
    let cases = fixtures();
    let workers = 4;
    let barrier = Barrier::new(workers);
    thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    check_outputs(&cases);
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("regex helper worker should finish");
        }
    });
}
