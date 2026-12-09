//! `docs/dev/architecture.md` に書いたパスが実在することのテスト
//!
//! ファイルの移動・改名・削除で構成図や本文が古くなった状態を `cargo test` で検出する。
//! 対象は構成図 (見出し「## ディレクトリ構成」の直後のコードブロック)・本文でバッククォートに囲んだパス・相対リンク。
//! 実在の判定は Git が管理するファイル (`git ls-files`) で行い、未追跡のローカルファイルでは通さない。
//! 本文のパスは末尾一致で調べるため、`mod.rs` のようにどこにでもある名前だけでは移動・削除を検出できない
//! (検出したいパスは `webui/mod.rs` のように親フォルダから書く)

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

// ======================================================================
// 定数
// ======================================================================

/// 検証対象のドキュメント (リポジトリルート相対)
const DOC: &str = "docs/dev/architecture.md";

/// 本文でパスとして扱うバッククォート内トークンの拡張子
const PATH_EXTENSIONS: [&str; 12] = [
    ".rs", ".ts", ".js", ".mjs", ".css", ".html", ".json", ".ps1", ".py", ".toml", ".md", ".pub",
];

/// リポジトリ外 (実行時にデータフォルダへ作られる) のため検証しないパス
const RUNTIME_PATHS: [&str; 5] = [
    "config.toml",
    "glossary.toml",
    "lokutrans-manifest.toml",
    "pending-tmp/",
    "resume/",
];

/// 構成図のコードブロックの直前に置く見出し
const TREE_HEADING: &str = "## ディレクトリ構成";

// ======================================================================
// ヘルパー
// ======================================================================

/// リポジトリのルート
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Git が管理するファイルと、その親ディレクトリを集める
///
/// 作業ツリーを走査すると、未追跡のローカルファイルでローカルだけ通り、クリーンな clone で落ちることがある。
/// そのためインデックスにあるファイル (`git ls-files --cached`) のうち、作業ツリーにも残るものだけを使う。
/// 新しく足したファイルは `git add` するまで存在しない扱いになる
///
/// # Arguments
/// * `root` - リポジトリのルート
///
/// # Returns
/// * `Vec<String>` - ルート相対の `/` 区切りパス。ディレクトリは末尾に `/` を付ける
fn collect_repo_paths(root: &Path) -> Vec<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--cached"])
        .output()
        .unwrap_or_else(|error| panic!("git ls-files を実行できない: {error}"));
    assert!(
        output.status.success(),
        "git ls-files が失敗した: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut paths = BTreeSet::new();
    for file in output.stdout.split(|byte| *byte == 0) {
        let file = String::from_utf8_lossy(file).into_owned();
        // 作業ツリーで消したがインデックスに残るファイルは除く
        if file.is_empty() || !root.join(&file).is_file() {
            continue;
        }
        for (index, _) in file.match_indices('/') {
            paths.insert(file[..=index].to_string());
        }
        paths.insert(file);
    }
    paths.into_iter().collect()
}

/// `*` (区切り `/` をまたがない任意の文字列) を含むパターンでパス全体を照合する
///
/// # Arguments
/// * `pattern` - 照合パターン
/// * `path` - 照合対象のパス
///
/// # Returns
/// * `bool` - 一致した場合は `true`
fn wildcard_match(pattern: &str, path: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == path,
        Some((head, tail)) => {
            let Some(rest) = path.strip_prefix(head) else {
                return false;
            };
            // `*` が食う長さを 0 から順に試す。`/` に達したら打ち切る
            for (index, ch) in rest.char_indices() {
                if wildcard_match(tail, &rest[index..]) {
                    return true;
                }
                if ch == '/' {
                    return false;
                }
            }
            wildcard_match(tail, "")
        }
    }
}

/// パス境界で切った末尾がパターンに一致するパスがあるか
///
/// `webui/view.rs` は `crates/lokutrans/src/webui/view.rs` に一致する
///
/// # Arguments
/// * `pattern` - 末尾として照合するパターン
/// * `paths` - リポジトリ内の全パス
///
/// # Returns
/// * `bool` - 一致するパスがある場合は `true`
fn exists_as_suffix(pattern: &str, paths: &[String]) -> bool {
    paths.iter().any(|path| {
        let body = path.strip_suffix('/').unwrap_or(path);
        wildcard_match(pattern, path)
            || body
                .match_indices('/')
                .any(|(index, _)| wildcard_match(pattern, &path[index + 1..]))
    })
}

/// 文字列がパスに使う文字 (ASCII の英数字と `/._-*`) だけでできているか
fn is_plain_path(token: &str) -> bool {
    !token.is_empty()
        && !token.starts_with('-')
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "/._-*".contains(ch))
}

/// バッククォートで囲んだトークンが本文のパスとして検証対象か
///
/// # Arguments
/// * `token` - バッククォート内の文字列
///
/// # Returns
/// * `bool` - `/` で終わるか既知の拡張子を持つ場合は `true`
fn is_path_token(token: &str) -> bool {
    is_plain_path(token)
        && (token.ends_with('/') || PATH_EXTENSIONS.iter().any(|ext| token.ends_with(ext)))
}

/// 文字列からバッククォートで囲んだトークンを取り出す
fn backtick_tokens(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

/// フェンスで囲んだコードブロックを除いた行と、構成図のコードブロックの行に分ける
///
/// 構成図は見出し `TREE_HEADING` のあとに最初に現れるコードブロック。見出しより前のコードブロックは使わない
///
/// # Arguments
/// * `doc` - ドキュメント全体
///
/// # Returns
/// * `(Vec<&str>, Vec<&str>)` - (本文の行, 構成図の行)。見出しや構成図が無ければ構成図は空
fn split_code_blocks(doc: &str) -> (Vec<&str>, Vec<&str>) {
    let mut prose = Vec::new();
    let mut tree = Vec::new();
    let mut in_block = false;
    let mut after_heading = false;
    let mut in_tree = false;
    let mut tree_done = false;
    for line in doc.lines() {
        if line.starts_with("```") {
            in_block = !in_block;
            in_tree = in_block && after_heading && !tree_done;
            if !in_block && after_heading {
                tree_done = true;
            }
            continue;
        }
        if in_tree {
            tree.push(line);
        } else if !in_block {
            if line.trim_end() == TREE_HEADING {
                after_heading = true;
            }
            prose.push(line);
        }
    }
    (prose, tree)
}

/// 構成図 (2 文字ずつの字下げで親子を表す一覧) からルート相対のパスを取り出す
///
/// 各行は `<字下げ><名前><空白><説明>` の形。字下げが 1 段より深い行と、名前がパスの形でない行は
/// 前の項目の説明の続きとして読み飛ばす。`foo.rs` の子は `foo/` 配下 (Rust の子モジュール) とみなす
///
/// # Arguments
/// * `lines` - 構成図の行
///
/// # Returns
/// * `Vec<String>` - ルート相対のパス (ディレクトリは末尾 `/`)
fn parse_tree(lines: &[&str]) -> Vec<String> {
    let mut stack: Vec<String> = Vec::new();
    let mut paths = Vec::new();
    for line in lines {
        let body = line.trim_start_matches(' ');
        let indent = line.len() - body.len();
        let Some(name) = body.split_whitespace().next() else {
            continue;
        };
        let depth = indent / 2;
        if indent % 2 != 0
            || depth > stack.len()
            || !is_plain_path(name)
            || !(name.ends_with('/') || name.contains('.'))
        {
            continue;
        }
        stack.truncate(depth);
        paths.push(format!("{}{name}", stack.concat()));
        stack.push(match name.strip_suffix(".rs") {
            Some(module) => format!("{module}/"),
            None if name.ends_with('/') => name.to_string(),
            None => format!("{name}/"),
        });
    }
    paths
}

/// 本文の相対リンク (`](../../foo)`) の宛先を取り出す
///
/// 外部 URL とページ内のアンカーだけのリンクは除き、宛先の `#` 以降は外す
fn relative_links(text: &str) -> Vec<&str> {
    text.split("](")
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .filter(|target| !target.contains("://") && !target.starts_with('#'))
        .map(|target| target.split('#').next().unwrap_or(target))
        .filter(|target| !target.is_empty())
        .collect()
}

/// ドキュメントの置き場所からの相対リンクを、ルート相対の `/` 区切りパスへ直す
///
/// # Arguments
/// * `doc_dir` - ドキュメントを置いたディレクトリ (ルート相対)
/// * `target` - リンクの宛先
///
/// # Returns
/// * `Option<String>` - ルートより上を指す場合は `None`
fn resolve_link(doc_dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(doc_dir).join(target).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    Some(parts.join("/"))
}

/// ドキュメント内で実在しないパスを列挙する
///
/// # Arguments
/// * `doc` - ドキュメント全体
/// * `doc_dir` - ドキュメントを置いたディレクトリ (ルート相対。相対リンクの起点)
/// * `paths` - リポジトリ内の全パス
///
/// # Returns
/// * `Vec<String>` - 見つからないパスと検出箇所の説明
fn find_missing_paths(doc: &str, doc_dir: &str, paths: &[String]) -> Vec<String> {
    let (prose, tree) = split_code_blocks(doc);
    let mut missing = Vec::new();

    // 構成図が読めないまま通らないよう、空なら欠落として報告する
    let tree_paths = parse_tree(&tree);
    if tree_paths.is_empty() {
        missing.push(format!(
            "構成図: 「{TREE_HEADING}」の直後のコードブロックが無いか、パスを読み取れない"
        ));
    }

    // 構成図はルート相対で完全一致させる
    for path in tree_paths {
        if !paths.iter().any(|actual| wildcard_match(&path, actual)) {
            missing.push(format!("構成図: {path}"));
        }
    }

    // 本文のパスはどこかのディレクトリの末尾に一致すること
    for token in prose.iter().flat_map(|line| backtick_tokens(line)) {
        if !is_path_token(token) || RUNTIME_PATHS.contains(&token) {
            continue;
        }
        if !exists_as_suffix(token, paths) {
            missing.push(format!("本文: {token}"));
        }
    }

    // 相対リンクはドキュメントの場所から解決して実在すること
    for target in prose.iter().flat_map(|line| relative_links(line)) {
        let found = resolve_link(doc_dir, target).is_some_and(|resolved| {
            paths
                .iter()
                .any(|actual| actual.strip_suffix('/').unwrap_or(actual) == resolved)
        });
        if !found {
            missing.push(format!("リンク: {target}"));
        }
    }

    missing.sort();
    missing.dedup();
    missing
}

// ======================================================================
// テスト
// ======================================================================

/// `architecture.md` に書いたパスがすべて実在すること
#[test]
fn architecture_doc_paths_exist() {
    let root = repo_root();
    let doc = fs::read_to_string(root.join(DOC))
        .unwrap_or_else(|error| panic!("{DOC} を読めない: {error}"));
    let paths = collect_repo_paths(&root);
    let doc_dir = DOC.rsplit_once('/').map_or("", |(dir, _)| dir);

    let missing = find_missing_paths(&doc, doc_dir, &paths);

    assert!(
        missing.is_empty(),
        "{DOC} に実在しないパスがある。移動・改名に合わせて更新すること:\n  {}",
        missing.join("\n  ")
    );
}

/// 構成図・本文・相対リンクのそれぞれで欠けたパスを検出すること
#[test]
fn find_missing_paths_reports_each_source() {
    let paths: Vec<String> = [
        "crates/",
        "crates/app/",
        "crates/app/src/",
        "crates/app/src/lib.rs",
        "crates/app/src/view.rs",
        "crates/app/src/view/",
        "crates/app/src/view/file.rs",
        "crates/app/ui/",
        "crates/app/ui/a-logic.ts",
        "docs/",
        "docs/dev/",
        "docs/dev/setup.md",
        "Cargo.toml",
    ]
    .map(String::from)
    .to_vec();
    let doc = "\
```
gone/                  見出しより前のコードブロックは構成図として読まない
```

## ディレクトリ構成

```text
crates/
  app/                 アプリ
    src/
      lib.rs           ライブラリ
                       gone.rs は説明の続きなので検証しない
      view.rs          状態
        file.rs        ファイルの状態
        lost.rs        削除済み
    old/               移動済み
Cargo.toml             ワークスペース
```

`ui/*-logic.ts` と `view/file.rs` は実在し、`ui/*.css` は欠落、`config.toml` は実行時のパスのため対象外。
[手順](setup.md) と [構成](../../Cargo.toml#ws) は実在し、[消えた](missing.md) は欠落、[外部](https://example.com/a.md) は対象外
";

    let missing = find_missing_paths(doc, "docs/dev", &paths);

    // 構成図は親をたどった完全パス (`.rs` の子はモジュールのフォルダ)、本文は末尾一致、リンクは文書の場所から解決する
    assert_eq!(
        missing,
        [
            "リンク: missing.md",
            "本文: ui/*.css",
            "構成図: crates/app/old/",
            "構成図: crates/app/src/view/lost.rs",
        ]
    );
}

/// 構成図の見出しやコードブロックが無いときは欠落として報告すること
///
/// 構成図を読めないまま検証が通ってしまうのを防ぐ
#[test]
fn find_missing_paths_reports_missing_tree() {
    let paths = vec!["Cargo.toml".to_string()];
    let expected =
        ["構成図: 「## ディレクトリ構成」の直後のコードブロックが無いか、パスを読み取れない"];

    // 見出しが無い (見出しより前のコードブロックは使わない)
    let without_heading = "```\nCargo.toml   ワークスペース\n```\n";
    assert_eq!(
        find_missing_paths(without_heading, "docs/dev", &paths),
        expected
    );

    // 見出しの直後のコードブロックが空
    let empty_tree = "## ディレクトリ構成\n\n```text\n```\n";
    assert_eq!(find_missing_paths(empty_tree, "docs/dev", &paths), expected);
}
