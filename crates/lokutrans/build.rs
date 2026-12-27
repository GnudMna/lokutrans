//! Windows リソース埋め込み、画面 (`ui/dist`) の埋め込み
//!
//! 更新署名の公開鍵は更新処理のクレート (`crates/lokutrans-updater/build.rs`) が埋め込む

use std::env;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(not(windows))]
compile_error!("lokutrans は Windows 専用です");

/// Windows リソースの著作権表記 (`LICENSE` と揃えて更新すること)
const LEGAL_COPYRIGHT: &str = "Copyright (c) 2026 GnudMna";

const APP_NAME: &str = env!("CARGO_PKG_NAME");

fn main() {
    warn_if_crt_not_static();
    embed_windows_resources();
    embed_ui_assets();
    warn_if_ui_dist_stale();
}

/// CRT が静的リンクにならない場合に警告する
///
/// 環境変数 `RUSTFLAGS` などがあると `.cargo/config.toml` の rustflags は使われず、
/// 静的 CRT (/MT) でビルドされる `CTranslate2` とリンク時に食い違うため、原因を示す
fn warn_if_crt_not_static() {
    let crt_static = env::var("CARGO_CFG_TARGET_FEATURE")
        .is_ok_and(|features| features.split(',').any(|feature| feature == "crt-static"));
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") && !crt_static {
        println!(
            "cargo:warning=CRT が静的リンクされません。環境変数 RUSTFLAGS などがあると .cargo/config.toml の rustflags は使われないため、必要なら -C target-feature=+crt-static を加えてください"
        );
    }
}

/// Windows のバージョン情報とアイコンを埋め込む
///
/// # Panics
/// リソースのコンパイルに失敗した場合
fn embed_windows_resources() {
    const ICON_PATH: &str = "../../assets/icon.ico";
    println!("cargo:rerun-if-changed={ICON_PATH}");

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ICON_PATH);
    res.set("ProductName", APP_NAME);
    res.set("FileDescription", APP_NAME);
    res.set("FileVersion", env!("CARGO_PKG_VERSION"));
    res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
    res.set("LegalCopyright", LEGAL_COPYRIGHT);

    if let Err(error) = res.compile() {
        panic!("Windows リソースの埋め込みに失敗: {error}");
    }
}

/// 画面 (`ui/dist`) を埋め込む一覧を `OUT_DIR` へ書き出す
///
/// ファイルごとに配信パス・MIME 型・`include_bytes!` を並べる。`ui/dist` は `ui/` で `pnpm run build` して作る
///
/// # Panics
/// `ui/dist/index.html` が無い、配信できない拡張子がある、または生成ファイルの書き込みに失敗した場合
fn embed_ui_assets() {
    const DIST_DIR: &str = "ui/dist";
    println!("cargo:rerun-if-changed={DIST_DIR}");

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(DIST_DIR);
    assert!(
        root.join("index.html").is_file(),
        "エラー: {DIST_DIR}/index.html がありません。ui/ で pnpm install と pnpm run build を実行してください"
    );
    let mut files = Vec::new();
    collect_files(&root, &mut files);
    files.sort();

    let mut source = String::from(
        "// build.rs が生成する。ui/dist の配信パス・MIME 型・中身
         static UI_ASSETS: &[(&str, &str, &[u8])] = &[
",
    );
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let relative = path
            .strip_prefix(&root)
            .unwrap_or_else(|err| panic!("{} が ui/dist 配下にありません: {err}", path.display()))
            .to_str()
            .unwrap_or_else(|| panic!("ui/dist のパスが UTF-8 ではありません: {}", path.display()))
            .replace('\\', "/");
        let mime = mime_type(path);
        writeln!(
            source,
            "    ({relative:?}, {mime:?}, include_bytes!({:?})),",
            path.display().to_string()
        )
        .unwrap_or_else(|err| panic!("UI 埋め込みファイルの組み立てに失敗: {err}"));
    }
    source.push_str(
        "];
",
    );

    let dest =
        Path::new(&env::var("OUT_DIR").unwrap_or_else(|err| panic!("OUT_DIR が読めません: {err}")))
            .join("ui_assets.rs");
    fs::write(&dest, source).unwrap_or_else(|err| {
        panic!("UI 埋め込みファイルの書き込みに失敗: {err}");
    });
}

/// 画面の入力 (`ui/` 配下のソース・設定と、画面が参照するアイコン) が `ui/dist` より新しければ警告する
///
/// 画面の自動再ビルドは Claude Code の Stop フックにしかなく、手で実行した cargo や
/// ブランチの切り替えのあとでは古い画面が埋め込まれるため、気付けるようにする。
/// 入力を `rerun-if-changed` に登録するので、画面を直すだけでも build.rs が再実行される
fn warn_if_ui_dist_stale() {
    const INPUTS: [&str; 7] = [
        "ui/src",
        "ui/index.html",
        "ui/vite.config.ts",
        "ui/package.json",
        "ui/tsconfig.json",
        "ui/tsconfig.node.json",
        "../../assets/icon.ico",
    ];
    // ロックファイルは pnpm ワークスペースのルート (リポジトリ直下) にある
    const LOCKFILE: &str = "../../pnpm-lock.yaml";

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for input in INPUTS.iter().copied().chain([LOCKFILE]) {
        let path = manifest_dir.join(input);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut files = Vec::new();
        if path.is_dir() {
            collect_files(&path, &mut files);
        } else if path.is_file() {
            files.push(path);
        }
        for file in files {
            let Ok(modified) = fs::metadata(&file).and_then(|meta| meta.modified()) else {
                continue;
            };
            if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
                newest = Some((modified, file));
            }
        }
    }

    let dist_index = manifest_dir.join("ui/dist/index.html");
    let Ok(dist_time) = fs::metadata(&dist_index).and_then(|meta| meta.modified()) else {
        return;
    };
    if let Some((time, path)) = newest
        && time > dist_time
    {
        println!(
            "cargo:warning=画面のソースが ui/dist より新しいため、古い画面が埋め込まれます ({})。crates/lokutrans/ui/ で pnpm run build を実行してください",
            path.display()
        );
    }
}

/// ディレクトリ配下のファイルを再帰的に集める
///
/// # Panics
/// ディレクトリを列挙できない場合
fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in
        fs::read_dir(dir).unwrap_or_else(|err| panic!("{} の列挙に失敗: {err}", dir.display()))
    {
        let path = entry
            .unwrap_or_else(|err| panic!("{} の列挙に失敗: {err}", dir.display()))
            .path();
        if path.is_dir() {
            collect_files(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// 拡張子から配信する MIME 型を決める
///
/// # Panics
/// Vite の出力に想定していない拡張子がある場合 (配信の取りこぼしを防ぐ)
fn mime_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        _ => panic!(
            "エラー: ui/dist に配信できない拡張子のファイルがあります: {}",
            path.display()
        ),
    }
}
