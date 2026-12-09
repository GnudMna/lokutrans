//! 公開 API の結合テスト (実モデルを使わない)
//!
//! 結合テストはファイルごとに別のバイナリになり、それぞれが `CTranslate2` などを静的リンクする。
//! リンクの回数を減らすため 1 つのバイナリにまとめ、各ファイルをモジュールとして読み込む。
//! 実モデルを使う `glossary_model.rs` (`#[ignore]`) だけは別に実行するため外に置く
//!
//! 絞り込みは `cargo test --test flow <モジュール名>::` (例: `cargo test --test flow robustness::`)

// `#[cfg(test)]` を付け、clippy.toml の allow-*-in-tests が `#[test]` の外の補助関数にも効くようにする
#[cfg(test)]
mod architecture_doc;
#[cfg(test)]
mod file_translation;
#[cfg(test)]
mod integration;
#[cfg(test)]
mod robustness;
