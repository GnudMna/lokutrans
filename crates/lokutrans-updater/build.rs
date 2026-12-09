//! 更新署名の公開鍵と、更新プログラムの Windows リソースの埋め込み
//!
//! `keys/update-signing/*.pub` の minisign 公開鍵を `OUT_DIR` へ書き出す

use std::env;
use std::fmt::Write;
use std::fs;
use std::path::Path;

// ======================================================================
// 定数
// ======================================================================

/// Windows リソースの著作権表記 (`LICENSE` と揃えて更新すること)
const LEGAL_COPYRIGHT: &str = "Copyright (c) 2026 GnudMna";
/// 更新署名の公開鍵 (minisign 形式 `*.pub`) を置くディレクトリ
const UPDATE_SIGNING_KEYS_DIR: &str = "../../keys/update-signing";
/// minisign 公開鍵の Base64 長 (署名方式 2 + 鍵 ID 8 + Ed25519 公開鍵 32 バイト)
const MINISIGN_PUBLIC_KEY_B64_LEN: usize = 56;
/// 更新プログラムのバイナリ名
const UPDATER_BIN_NAME: &str = "lokutrans-updater";
/// アイコン
const ICON_PATH: &str = "../../assets/icon.ico";
/// 更新プログラムのマニフェスト
///
/// 更新画面の `TaskDialogIndirect` は Common Controls v6 にしか無い。
/// 名前に `updater` を含む実行ファイルは、`asInvoker` の指定が無いとインストーラーとみなされ管理者権限を求められる
const MANIFEST_PATH: &str = "lokutrans-updater.manifest";

fn main() {
    println!("cargo:rerun-if-changed={UPDATE_SIGNING_KEYS_DIR}");
    println!("cargo:rerun-if-changed={ICON_PATH}");
    println!("cargo:rerun-if-changed={MANIFEST_PATH}");
    warn_if_crt_not_static();
    embed_update_signing_keys();
    embed_windows_resources();
}

// ======================================================================
// CRT の静的リンク
// ======================================================================

/// CRT が静的リンクにならない場合に警告する
///
/// 更新プログラムは `%TEMP%` へ単体でコピーして動かすため、VC++ 再頒布可能パッケージに頼れない。
/// 環境変数 `RUSTFLAGS` などがあると `.cargo/config.toml` の rustflags は使われないため、原因を示す
fn warn_if_crt_not_static() {
    let crt_static = env::var("CARGO_CFG_TARGET_FEATURE")
        .is_ok_and(|features| features.split(',').any(|feature| feature == "crt-static"));
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") && !crt_static {
        println!(
            "cargo:warning=CRT が静的リンクされません。環境変数 RUSTFLAGS などがあると .cargo/config.toml の rustflags は使われないため、必要なら -C target-feature=+crt-static を加えてください"
        );
    }
}

// ======================================================================
// Windows リソース
// ======================================================================

/// アイコン・バージョン情報・マニフェストを更新プログラムへ埋め込む
///
/// ライブラリとして本体へリンクされるため、対象をバイナリに限る
///
/// # Panics
/// リソースのコンパイルに失敗した場合
fn embed_windows_resources() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ICON_PATH);
    res.set_manifest_file(MANIFEST_PATH);
    res.set("ProductName", "Lokutrans");
    res.set("FileDescription", "Lokutrans の更新");
    res.set("FileVersion", env!("CARGO_PKG_VERSION"));
    res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
    res.set("LegalCopyright", LEGAL_COPYRIGHT);

    if let Err(error) = res.compile_for(UPDATER_BIN_NAME) {
        panic!("Windows リソースの埋め込みに失敗: {error}");
    }
}

// ======================================================================
// 更新署名の公開鍵
// ======================================================================

/// `keys/update-signing/*.pub` の公開鍵を `OUT_DIR` へ書き出す
///
/// ファイル名順に並べる。ディレクトリや `*.pub` が無ければ空の一覧になる (署名検証は常に失敗)
///
/// # Panics
/// `OUT_DIR` が無い、公開鍵の形式が不正、または生成ファイルの書き込みに失敗した場合
fn embed_update_signing_keys() {
    let out_dir = env::var("OUT_DIR").unwrap_or_else(|err| panic!("OUT_DIR が読めません: {err}"));
    let dest = Path::new(&out_dir).join("update_signing_keys.rs");

    let mut paths = match fs::read_dir(UPDATE_SIGNING_KEYS_DIR) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .unwrap_or_else(|err| panic!("更新署名鍵ディレクトリの列挙に失敗: {err}"))
                    .path()
            })
            .filter(|path| path.extension().is_some_and(|ext| ext == "pub"))
            .collect::<Vec<_>>(),
        Err(_) => Vec::new(),
    };
    paths.sort();

    let mut source = String::from(
        "// build.rs が生成する。keys/update-signing/*.pub の minisign 公開鍵 (Base64)
         static UPDATE_SIGNING_KEYS: &[&str] = &[
",
    );
    for path in &paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let key = read_minisign_public_key(path);
        writeln!(source, "    \"{key}\",")
            .unwrap_or_else(|err| panic!("公開鍵の一覧の組み立てに失敗: {err}"));
    }
    source.push_str(
        "];
",
    );

    fs::write(&dest, source).unwrap_or_else(|err| {
        panic!("更新署名鍵埋め込みファイルの書き込みに失敗: {err}");
    });
}

/// minisign 形式の公開鍵ファイルから Base64 行を取り出す
///
/// 1 行目は `untrusted comment:`、2 行目が鍵本体
///
/// # Panics
/// 読み込みに失敗した、または形式が不正な場合
fn read_minisign_public_key(path: &Path) -> String {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("更新署名鍵の読み込みに失敗: {}: {err}", path.display()));
    let mut lines = text.lines();
    let comment = lines.next().unwrap_or_default();
    let key = lines.next().unwrap_or_default().trim();
    let valid = comment.starts_with("untrusted comment:")
        && key.len() == MINISIGN_PUBLIC_KEY_B64_LEN
        && key.starts_with("RW")
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=');
    assert!(
        valid,
        "エラー: minisign 公開鍵の形式が不正です: {}",
        path.display()
    );
    key.to_string()
}
