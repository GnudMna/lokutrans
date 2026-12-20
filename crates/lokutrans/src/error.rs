//! アプリ全体で使うエラー型
//!
//! 設定・モデル・翻訳などの失敗を列挙で分け、UI が種類ごとに分岐できるようにする

use std::io;
use std::path::PathBuf;

use crate::detect::{Language, TranslationDirection};

// ======================================================================
// クレート共通エラー
// ======================================================================

/// `lokutrans` のエラー
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 入出力に失敗した
    #[error("入出力エラー: {0}")]
    Io(#[from] io::Error),
    /// 設定ファイルの解析または書き出しに失敗した
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// モデルの取得・配置・読み込みに失敗した
    #[error(transparent)]
    Model(#[from] ModelError),
    /// 翻訳に失敗した
    #[error(transparent)]
    Translate(#[from] TranslateError),
    /// ユーザーが翻訳を取り消した
    #[error("翻訳を取り消しました")]
    Cancelled,
    /// ユーザーがモデル取得を取り消した
    #[error("モデル取得を取り消しました")]
    FetchCancelled,
    /// PDF の処理に失敗した
    #[error(transparent)]
    Pdf(#[from] PdfError),
    /// テキスト・Markdown・字幕ファイルの処理に失敗した
    #[error(transparent)]
    TextFile(#[from] TextFileError),
    /// クリップボード操作に失敗した
    #[error(transparent)]
    Clipboard(#[from] ClipboardError),
    /// 通知の表示に失敗した
    #[error(transparent)]
    Notify(#[from] NotifyError),
    /// ログイン時の自動起動の登録に失敗した
    #[error(transparent)]
    Autostart(#[from] AutostartError),
    /// トレイの作成に失敗した
    #[error(transparent)]
    Tray(#[from] TrayError),
    /// ホットキーの初期化に失敗した
    #[error(transparent)]
    Hotkey(#[from] HotkeyError),
}

/// 設定 TOML の読み書き失敗
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// TOML の解析に失敗した
    #[error("設定の読み書きに失敗しました: {0}")]
    Parse(String),
    /// TOML の書き出しに失敗した
    #[error("設定の読み書きに失敗しました: {0}")]
    Serialize(String),
}

/// モデル取得・配置・読み込みの失敗
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// 配置先の空き容量が足りない
    #[error(
        "ディスクの空き容量が不足しています (必要 {} / 空き {})。配置先: {}",
        format_bytes(*.needed),
        format_bytes(*.available),
        .path.display()
    )]
    InsufficientDisk {
        /// 必要なバイト数 (取得残り + 配置用の余裕)
        needed: u64,
        /// 呼び出し元に使える空きバイト
        available: u64,
        /// 空きを確認した配置先
        path: PathBuf,
    },
    /// 空き容量の取得に失敗した
    #[error("ディスクの空き容量を確認できません ({detail})。配置先: {}", .path.display())]
    DiskQueryFailed {
        /// 空きを確認しようとした配置先
        path: PathBuf,
        /// API の説明
        detail: String,
    },
    /// ピンしたサイズがダウンロード可能な範囲外
    #[error("{name} の固定サイズ ({size}) がダウンロード可能な範囲外です")]
    PinSizeOutOfRange {
        /// ファイル名
        name: &'static str,
        /// ピンしたバイトサイズ
        size: u64,
    },
    /// パス区切りを含むなど、書き込み先として不正
    #[error("ファイル名が不正です: {name}")]
    UnsafeFileName {
        /// 拒否した名前
        name: &'static str,
    },
    /// README など推論に不要なパス
    #[error("{name} は取得対象外です")]
    SkippedPath {
        /// 対象外の名前
        name: &'static str,
    },
    /// 応答がピンサイズを超えた
    #[error("{name} のダウンロードをサイズ上限で打ち切りました")]
    DownloadTooLarge {
        /// ファイル名
        name: &'static str,
    },
    /// 完了後の SHA-256 がピンと一致しない
    #[error("{name} の SHA-256 が固定値と一致しません")]
    Integrity {
        /// ファイル名
        name: &'static str,
    },
    /// 書き込み済みサイズがピンと一致しない
    #[error("{name} のサイズが固定値 ({expected}) と一致しません (actual={actual})")]
    SizeMismatch {
        /// ファイル名
        name: &'static str,
        /// ピンしたバイトサイズ
        expected: u64,
        /// 実測バイトサイズ
        actual: u64,
    },
    /// 通信がタイムアウトした
    #[error(
        "通信がタイムアウトしました ({kind})。ネットワークを確認し、「再取得」で続きから再開できます"
    )]
    Timeout {
        /// `ureq` のタイムアウト種別
        kind: String,
    },
    /// 通信・保存など、続きから再開できる失敗
    #[error("{0}")]
    Transient(String),
    /// スナップショットに推論用ファイルが足りない
    #[error(
        "{} に推論用ファイル (model.bin / config.json / SentencePiece) が不足しています",
        .path.display()
    )]
    MissingInferenceFiles {
        /// 不足していたディレクトリ
        path: PathBuf,
    },
    /// マニフェスト TOML の解析に失敗した
    #[error("{} の解析に失敗しました: {detail}", .path.display())]
    ManifestParse {
        /// マニフェストのパス
        path: PathBuf,
        /// 解析器の説明
        detail: String,
    },
    /// マニフェストを書くときに `model.bin` が無い
    #[error("{} に model.bin がありません", .path.display())]
    ManifestMissingModel {
        /// モデルディレクトリ
        path: PathBuf,
    },
    /// マニフェストの書き出しに失敗した
    #[error("モデルマニフェストの書き出しに失敗しました: {0}")]
    ManifestSerialize(String),
    /// `CTranslate2` の読み込みに失敗した
    #[error("{direction}モデルの読み込みに失敗しました: {detail}")]
    LoadFailed {
        /// 読み込めなかった方向
        direction: TranslationDirection,
        /// 読み込み器の説明
        detail: String,
    },
}

/// 翻訳要求の失敗
#[derive(Debug, thiserror::Error)]
pub enum TranslateError {
    /// ワーカーが切れている
    #[error("翻訳エンジンが停止しています")]
    EngineStopped,
    /// 指定方向の翻訳器がメモリに無い
    #[error("{0}モデルが読み込まれていません")]
    ModelNotLoaded(TranslationDirection),
    /// 入力が空
    #[error("翻訳する文字がありません")]
    EmptyInput,
    /// 取得または推論スレッドを起動できない
    #[error("翻訳エンジンを起動できませんでした: {0}")]
    StartFailed(String),
    /// 推論本体が失敗した
    #[error("翻訳に失敗しました: {0}")]
    Inference(String),
    /// バッチ結果の件数が入力と違う
    #[error("翻訳結果の件数が入力と一致しません")]
    CountMismatch,
    /// 選んでいるモデルが訳せない言語の組 (FuguMT・quickmt は英日・日英だけ)
    #[error("{0} は選んでいるモデルでは訳せません。設定の「翻訳モデル」で Hy-MT3 を選んでください")]
    UnsupportedDirection(TranslationDirection),
}

/// PDF の読み込み・書き換え・保存の失敗
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    /// 同梱の `pdfium.dll` が無い
    #[error("PDF の処理に必要な pdfium.dll が見つかりません。再インストールしてください: {}", .path.display())]
    LibraryMissing {
        /// 探した場所
        path: PathBuf,
    },
    /// `pdfium.dll` を読み込めない
    #[error("PDF の処理に必要な pdfium.dll を読み込めませんでした: {0}")]
    LibraryLoad(String),
    /// パスワードで保護されている
    #[error("パスワードで保護された PDF は翻訳できません")]
    Encrypted,
    /// PDF として開けない
    #[error("PDF を開けませんでした: {0}")]
    Open(String),
    /// 訳せる文字が 1 つも無い
    #[error("翻訳できる文字が見つかりません。スキャンした画像だけの PDF は翻訳できません")]
    NoText,
    /// 訳し先の言語は PDF の訳文として正しく描けない
    #[error(
        "{0} への PDF 翻訳は未対応です (文字の並べ替え・字形の合成ができず、正しく表示できません)。テキストなど別の形式で翻訳してください"
    )]
    UnsupportedScript(Language),
    /// 訳文に使う日本語フォントがシステムに無い
    #[error("訳文に使うフォント (BIZ UDPゴシック・游ゴシック・メイリオなど) が見つかりません")]
    FontMissing,
    /// フォントの読み込みまたは埋め込みに失敗した
    #[error("訳文のフォントを埋め込めませんでした: {0}")]
    Font(String),
    /// ページの書き換えに失敗した
    #[error("PDF の書き換えに失敗しました: {0}")]
    Edit(String),
    /// 書き出しに失敗した
    #[error("翻訳した PDF を保存できませんでした ({detail}): {}", .path.display())]
    Save {
        /// 保存先
        path: PathBuf,
        /// 失敗の詳細
        detail: String,
    },
}

/// テキスト・Markdown・字幕・HTML・Word ファイルの読み込みと保存の失敗
#[derive(Debug, thiserror::Error)]
pub enum TextFileError {
    /// ファイルを読み込めない
    #[error("ファイルを読み込めませんでした ({detail}): {}", .path.display())]
    Read {
        /// 読み込もうとしたファイル
        path: PathBuf,
        /// 失敗の詳細
        detail: String,
    },
    /// 文字コードを判別できない
    #[error(
        "文字コードを読み取れませんでした。UTF-8・UTF-16・Shift_JIS 以外、またはテキストではないファイルは翻訳できません"
    )]
    Encoding,

    /// 宣言された文字コードと中身が合わない
    #[error(
        "ファイルに書かれた文字コードの指定と中身が合いません。指定を直すか、UTF-8 で保存し直して指定も UTF-8 にしてください"
    )]
    CharsetMismatch,
    /// 訳せる文字が 1 つも無い
    #[error("翻訳できる文字が見つかりません")]
    NoText,
    /// MHTML の境界か HTML の部分が見つからない
    #[error("MHTML の形式を読み取れませんでした (HTML の部分が見つかりません)")]
    InvalidMhtml,
    /// Word 文書 (`.docx`) として読めない
    #[error(
        "Word 文書を読み取れませんでした。パスワードで保護された文書や、.docx 以外の形式 (.doc など) は翻訳できません"
    )]
    InvalidWord,
    /// 書き出しに失敗した
    #[error("翻訳したファイルを保存できませんでした ({detail}): {}", .path.display())]
    Save {
        /// 保存先
        path: PathBuf,
        /// 失敗の詳細
        detail: String,
    },
}

/// クリップボード操作の失敗
#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    /// クリップボードを開けない
    #[error("クリップボード操作に失敗しました: {0}")]
    Open(String),
    /// 文字列を読めない
    #[error("クリップボード操作に失敗しました: {0}")]
    Read(String),
    /// 文字列を書けない
    #[error("クリップボード操作に失敗しました: {0}")]
    Write(String),
}

/// トースト通知の失敗
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// トーストの表示に失敗した
    #[error("通知の表示に失敗しました: {0}")]
    Show(String),
    /// アプリ ID の登録に失敗した
    #[error("通知の表示に失敗しました: {0}")]
    Register(String),
}

/// ログイン時起動の登録失敗
#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    /// 実行ファイルパスが UTF-8 でない
    #[error(
        "ログイン時の自動起動を設定できませんでした: 実行ファイルのパスを UTF-8 として扱えません"
    )]
    PathNotUtf8,
    /// 実行ファイルの場所を特定できない
    #[error("ログイン時の自動起動を設定できませんでした: 実行ファイルの場所を特定できません: {0}")]
    ExePath(String),
    /// レジストリの読み書きに失敗した
    #[error("ログイン時の自動起動を設定できませんでした: {0}")]
    Registry(String),
}

/// トレイ作成の失敗
#[derive(Debug, thiserror::Error)]
pub enum TrayError {
    /// アイコン画像を作れない
    #[error("トレイアイコンの作成に失敗しました: {0}")]
    Icon(String),
    /// メニュー項目を組めない
    #[error("トレイの作成に失敗しました: {0}")]
    Menu(String),
    /// トレイアイコンを出せない
    #[error("トレイの作成に失敗しました: {0}")]
    Create(String),
}

/// グローバルホットキー初期化の失敗
#[derive(Debug, thiserror::Error)]
pub enum HotkeyError {
    /// マネージャを作れない
    #[error("ホットキーの初期化に失敗しました: {0}")]
    Init(String),
}

impl Error {
    /// ユーザー取り消しによる失敗か
    ///
    /// # Arguments
    /// * `self` - 判定するエラー
    ///
    /// # Returns
    /// * `bool` - 翻訳またはモデル取得の取り消しなら `true`
    #[must_use]
    pub const fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled | Self::FetchCancelled)
    }

    /// モデル取得の取り消しによる失敗か
    ///
    /// # Arguments
    /// * `self` - 判定するエラー
    ///
    /// # Returns
    /// * `bool` - `FetchCancelled` なら `true`
    #[must_use]
    pub const fn is_fetch_cancelled(&self) -> bool {
        matches!(self, Self::FetchCancelled)
    }

    /// ディスク空き不足による失敗か
    ///
    /// # Arguments
    /// * `self` - 判定するエラー
    ///
    /// # Returns
    /// * `bool` - `ModelError::InsufficientDisk` なら `true`
    #[must_use]
    pub const fn is_insufficient_disk(&self) -> bool {
        matches!(self, Self::Model(ModelError::InsufficientDisk { .. }))
    }

    /// 空き不足または空き確認失敗で取得を止めるべきか
    ///
    /// # Arguments
    /// * `self` - 判定するエラー
    ///
    /// # Returns
    /// * `bool` - `InsufficientDisk` または `DiskQueryFailed` なら `true`
    #[must_use]
    pub const fn is_disk_blocked(&self) -> bool {
        matches!(
            self,
            Self::Model(ModelError::InsufficientDisk { .. } | ModelError::DiskQueryFailed { .. })
        )
    }

    /// モデル取得の通信失敗か (再取得で続きから再開できる)
    ///
    /// # Arguments
    /// * `self` - 判定するエラー
    ///
    /// # Returns
    /// * `bool` - タイムアウトまたは一時的な取得失敗なら `true`
    #[must_use]
    pub const fn is_fetch_transient(&self) -> bool {
        matches!(
            self,
            Self::Model(ModelError::Timeout { .. } | ModelError::Transient(_))
        )
    }
}

/// バイト数をユーザー向けの KB / MB 表示にする
///
/// # Arguments
/// * `bytes` - バイト数
///
/// # Returns
/// * `String` - `123 KB` または `2 MB`
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes < MIB {
        format!("{} KB", bytes / KIB)
    } else {
        format!("{} MB", bytes.div_ceil(MIB))
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// 取り消しとディスク不足を種類で見分けられること
    #[test]
    fn error_kinds_are_distinguishable() {
        assert!(Error::Cancelled.is_cancelled());
        assert!(!Error::Cancelled.is_fetch_cancelled());
        assert!(Error::FetchCancelled.is_cancelled());
        assert!(Error::FetchCancelled.is_fetch_cancelled());
        assert!(!Error::Translate(TranslateError::EmptyInput).is_cancelled());

        let disk = Error::from(ModelError::InsufficientDisk {
            needed: 400 * 1024 * 1024,
            available: 10 * 1024 * 1024,
            path: PathBuf::from(r"D:\data\models"),
        });
        assert!(disk.is_insufficient_disk());
        assert!(disk.is_disk_blocked());
        assert!(!disk.is_cancelled());
        assert!(!disk.is_fetch_transient());
        assert!(disk.to_string().contains("空き容量"));
        assert!(disk.to_string().contains("400 MB"));
        assert!(disk.to_string().contains(r"D:\data\models"));

        let query = Error::from(ModelError::DiskQueryFailed {
            path: PathBuf::from(r"E:\usb\models"),
            detail: "アクセスが拒否されました".to_owned(),
        });
        assert!(!query.is_insufficient_disk());
        assert!(query.is_disk_blocked());
        assert!(!query.is_fetch_transient());
        assert!(query.to_string().contains("確認できません"));
        assert!(query.to_string().contains(r"E:\usb\models"));

        let timeout = Error::from(ModelError::Timeout {
            kind: "Connect".to_owned(),
        });
        assert!(timeout.is_fetch_transient());
        assert!(!timeout.is_insufficient_disk());
        assert!(!timeout.is_disk_blocked());
    }

    /// バイト表示が KB / MB に分かれること
    #[test]
    fn format_bytes_switches_unit() {
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2 MB");
    }

    /// 翻訳エラーの表示が固定文言であること
    #[test]
    fn translate_error_messages_are_stable() {
        assert_eq!(
            Error::from(TranslateError::EmptyInput).to_string(),
            "翻訳する文字がありません"
        );
        assert_eq!(
            Error::from(TranslateError::CountMismatch).to_string(),
            "翻訳結果の件数が入力と一致しません"
        );
        assert_eq!(
            Error::from(TranslateError::ModelNotLoaded(TranslationDirection::EnJa)).to_string(),
            "英→日モデルが読み込まれていません"
        );
        assert_eq!(
            Error::from(TranslateError::StartFailed(
                "スレッドを作れません".to_owned()
            ))
            .to_string(),
            "翻訳エンジンを起動できませんでした: スレッドを作れません"
        );
    }

    /// 空き容量エラーはパスを含むこと
    #[test]
    fn insufficient_disk_includes_path() {
        let error = ModelError::InsufficientDisk {
            needed: 512 * 1024,
            available: 128 * 1024,
            path: Path::new(r"C:\cache").to_path_buf(),
        };
        let text = error.to_string();
        assert!(text.contains("512 KB"));
        assert!(text.contains("128 KB"));
        assert!(text.contains(r"C:\cache"));
    }
}
