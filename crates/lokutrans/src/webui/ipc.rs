//! 画面 (`ui/`) から届く操作
//!
//! 画面は `window.ipc.postMessage` で `{"cmd": "...", ...}` の JSON を送る
//! 埋め込んだ画面以外 (別の出どころ) から届いたものは捨てる

use lokutrans::documents::BundledDocument;
use lokutrans::models::ModelFamily;
use lokutrans::{ColorScheme, DirectionMode, FileLayout, FileOutputMode, FontScale};
use serde::Deserialize;
use wry::http::Request;

use super::assets::ORIGIN_HOST;
use super::view::{ExternalLink, SettingToggle, WorkspaceMode};
use crate::desktop::hotkey::HotkeySlot;

/// 画面からの操作
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "cmd",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(super) enum UiMessage {
    /// 画面の読み込みが終わった。現在の状態を送り直す
    Ready,
    /// 入力欄の内容が変わった
    SetInput {
        /// 入力欄の文字列
        text: String,
        /// 画面が最後に反映した `input_rev`。バックエンドの現在値と違えば古い送信として捨てる
        input_rev: u64,
    },
    /// 入力欄を翻訳する
    Translate {
        /// 入力欄の文字列 (画面からの最新)
        text: String,
    },
    /// 進行中の翻訳を取り消す
    CancelTranslate,
    /// 翻訳方向を切り替える
    SetDirection {
        /// 新しい方向
        mode: DirectionMode,
    },
    /// 訳す元と訳し先の選択欄から翻訳方向を切り替える
    SetLanguages {
        /// 訳す元 (`auto` か言語コード)
        source: String,
        /// 訳し先 (`auto` か言語コード)
        target: String,
    },
    /// beam 幅を切り替える
    SetBeamSize {
        /// 新しい beam 幅
        beam_size: usize,
    },
    /// 翻訳モデルを切り替える
    SetModel {
        /// 新しい系統
        model: ModelFamily,
    },
    /// 入力と出力を入れ替える
    SwapSides,
    /// 入力欄と出力欄を空にする
    ClearPanes,
    /// クリップボードの文字を入力欄へ入れる
    PasteInput,
    /// 出力をクリップボードへコピーする
    CopyOutput,
    /// 開く画面を切り替える
    SetWorkspace {
        /// 切り替え先
        mode: WorkspaceMode,
    },
    /// ファイル選択ダイアログで訳すファイルを選ぶ
    PickFiles,
    /// 一覧から 1 つのファイルを外す
    RemoveFile {
        /// 一覧での位置
        index: usize,
        /// 画面が見ていたパス。一覧が変わっていれば外さない
        path: String,
    },
    /// 選んだファイルと結果を消す
    ClearFiles,
    /// 出力形式を切り替える
    SetFileLayout {
        /// 新しい出力形式
        layout: FileLayout,
    },
    /// 保存先の決め方を切り替える
    SetFileOutput {
        /// 新しい決め方
        output: FileOutputMode,
    },
    /// 「指定したフォルダ」で保存するフォルダを選ぶ
    PickOutputDir,
    /// 選んだファイルを訳す
    TranslateFiles {
        /// 途中経過を捨てて最初から訳すか。`false` なら途中経過があれば続きから訳す
        fresh: bool,
    },
    /// 進行中のファイル翻訳を取り消す
    CancelFileTranslate,
    /// 訳したファイルを関連付けられたアプリで開く
    OpenOutput {
        /// 結果に載っている保存したファイル。載っていなければ開かない
        path: String,
    },
    /// 訳したファイルをエクスプローラーで表示する
    RevealOutput {
        /// 結果に載っている保存したファイル。載っていなければ表示しない
        path: String,
    },
    /// 履歴を入力欄と出力欄へ戻す
    RestoreHistory {
        /// 一覧での位置 (新しい順)
        index: usize,
        /// 画面が見ていた記録の識別キー。一覧が変わっていれば戻さない
        key: String,
    },
    /// 履歴を 1 件消す
    RemoveHistory {
        /// 一覧での位置 (新しい順)
        index: usize,
        /// 画面が見ていた記録の識別キー。一覧が変わっていれば消さない
        key: String,
    },
    /// 履歴をすべて消す
    ClearHistory,
    /// 用語を足す。同じ組と向きで同じ語句があれば訳を上書きする
    AddGlossary {
        /// 元の語句
        source: String,
        /// 訳し先
        target: String,
        /// 元の語句の言語 (言語コード)
        source_language: String,
        /// 訳し先の言語 (言語コード)
        target_language: String,
        /// 向き (`both` / `one-way`)
        way: String,
    },
    /// 用語を 1 件消す
    RemoveGlossary {
        /// 一覧での位置
        index: usize,
        /// 画面が見ていた語句。一覧が変わっていれば消さない
        source: String,
        /// 画面が見ていた組と向き
        key: String,
    },
    /// 項目をオン・オフする
    SetToggle {
        /// 項目
        toggle: SettingToggle,
        /// オンにするか
        enabled: bool,
    },
    /// 配色を切り替える
    SetColorScheme {
        /// 新しい配色
        scheme: ColorScheme,
    },
    /// 文字サイズを切り替える
    SetFontSize {
        /// 新しい文字サイズ
        size: FontScale,
    },
    /// 固定版モデルを取り直す
    RefreshModels,
    /// モデルの取得を中止する
    CancelFetch,
    /// 途中経過の一覧を読み直す
    RefreshCheckpoints,
    /// 途中経過を 1 つ消す
    RemoveCheckpoint {
        /// 一覧に載っている途中経過のファイル。一覧に無ければ消さない
        path: String,
    },
    /// 途中経過をすべて消す
    RemoveAllCheckpoints,
    /// ホットキーのキー入力を待つ
    StartHotkeyCapture {
        /// 割り当てを変える枠
        slot: HotkeySlot,
    },
    /// ホットキーのキー入力待ちをやめる
    CancelHotkeyCapture,
    /// 押されたキーをホットキーに割り当てる
    AssignHotkey {
        /// 割り当てを変える枠
        slot: HotkeySlot,
        /// 押されたキー (`Ctrl+Alt+KeyT` など。キーは `KeyboardEvent.code`)
        keys: String,
    },
    /// ホットキーを既定に戻す
    ResetHotkeys,
    /// 同梱文書を開く
    OpenDocument {
        /// 文書
        document: BundledDocument,
    },
    /// 外部のページをブラウザで開く
    OpenLink {
        /// ページ
        link: ExternalLink,
    },
    /// 新しい版があるか確認する
    CheckUpdate,
    /// 確認で見つかった版を適用する。適用後はアプリを終了する
    ApplyUpdate,
}

/// IPC の要求を操作として読む
///
/// # Arguments
/// * `request` - WebView2 から届いた要求 (URI は送り元のページ)
///
/// # Returns
/// * `Option<UiMessage>` - 埋め込んだ画面からの正しい操作なら `Some`
pub(super) fn parse(request: &Request<String>) -> Option<UiMessage> {
    if request.uri().host() != Some(ORIGIN_HOST) {
        log::warn!(
            "埋め込んだ画面以外からの操作を捨てました: {}",
            request.uri()
        );
        return None;
    }
    match serde_json::from_str(request.body()) {
        Ok(message) => Some(message),
        Err(error) => {
            log::warn!("画面からの操作を読めません: {error}");
            None
        }
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn request(uri: &str, body: &str) -> Request<String> {
        Request::builder()
            .uri(uri)
            .body(body.to_owned())
            .expect("request")
    }

    /// 画面のテストが使う操作の見本 (`ui/test/ipc-contract.test.ts` が画面の送る操作と突き合わせる) をすべて読めること
    #[test]
    fn parse_reads_every_sample_the_ui_sends() {
        let samples: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../ui/test/fixtures/ipc-messages.json"))
                .expect("見本は JSON の配列");
        assert_ne!(samples.len(), 0, "見本が空です");
        let page = "http://lokutrans.localhost/index.html";
        for sample in samples {
            let body = sample.to_string();
            assert!(
                parse(&request(page, &body)).is_some(),
                "読めない操作です: {body}"
            );
        }
    }

    /// 引数の無い操作と引数付きの操作を読めること
    #[test]
    fn parse_reads_commands_with_and_without_fields() {
        let page = "http://lokutrans.localhost/index.html";
        assert_eq!(
            parse(&request(page, r#"{"cmd":"ready"}"#)),
            Some(UiMessage::Ready)
        );
        assert_eq!(
            parse(&request(page, r#"{"cmd":"translate","text":"Hello"}"#)),
            Some(UiMessage::Translate {
                text: "Hello".to_owned()
            })
        );
        // フィールド名は画面側の camelCase
        assert_eq!(
            parse(&request(page, r#"{"cmd":"set_beam_size","beamSize":6}"#)),
            Some(UiMessage::SetBeamSize { beam_size: 6 })
        );
        assert_eq!(
            parse(&request(page, r#"{"cmd":"set_direction","mode":"ja-en"}"#)),
            Some(UiMessage::SetDirection {
                mode: DirectionMode::JaEn
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_languages","source":"auto","target":"fr"}"#
            )),
            Some(UiMessage::SetLanguages {
                source: "auto".to_owned(),
                target: "fr".to_owned()
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_direction","mode":"zh-hant-ja"}"#
            )),
            Some(UiMessage::SetDirection {
                mode: DirectionMode::from_code("zh-hant-ja").expect("mode")
            })
        );
        assert_eq!(
            parse(&request(page, r#"{"cmd":"set_model","model":"quickmt"}"#)),
            Some(UiMessage::SetModel {
                model: ModelFamily::QuickMt
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"remove_history","index":2,"key":"1700000000-00ff"}"#
            )),
            Some(UiMessage::RemoveHistory {
                index: 2,
                key: "1700000000-00ff".to_owned()
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"add_glossary","source":"Paris","target":"パリ","sourceLanguage":"fr","targetLanguage":"ja","way":"one-way"}"#
            )),
            Some(UiMessage::AddGlossary {
                source: "Paris".to_owned(),
                target: "パリ".to_owned(),
                source_language: "fr".to_owned(),
                target_language: "ja".to_owned(),
                way: "one-way".to_owned()
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"remove_glossary","index":0,"source":"Rust","key":"en-ja-both"}"#
            )),
            Some(UiMessage::RemoveGlossary {
                index: 0,
                source: "Rust".to_owned(),
                key: "en-ja-both".to_owned()
            })
        );
    }

    /// ファイル翻訳の操作を読めること
    #[test]
    fn parse_reads_file_commands() {
        let page = "http://lokutrans.localhost/index.html";
        assert_eq!(
            parse(&request(page, r#"{"cmd":"set_workspace","mode":"file"}"#)),
            Some(UiMessage::SetWorkspace {
                mode: WorkspaceMode::File
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_workspace","mode":"settings"}"#
            )),
            Some(UiMessage::SetWorkspace {
                mode: WorkspaceMode::Settings
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"remove_file","index":1,"path":"C:\\docs\\a.pdf"}"#
            )),
            Some(UiMessage::RemoveFile {
                index: 1,
                path: r"C:\docs\a.pdf".to_owned()
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_file_layout","layout":"side-by-side"}"#
            )),
            Some(UiMessage::SetFileLayout {
                layout: FileLayout::SideBySide
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_file_output","output":"ask"}"#
            )),
            Some(UiMessage::SetFileOutput {
                output: FileOutputMode::Ask
            })
        );
        assert_eq!(
            parse(&request(page, r#"{"cmd":"translate_files","fresh":true}"#)),
            Some(UiMessage::TranslateFiles { fresh: true })
        );
    }

    /// 設定の操作を読めること
    #[test]
    fn parse_reads_settings_commands() {
        let page = "http://lokutrans.localhost/index.html";
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"set_toggle","toggle":"notifyTranslationText","enabled":true}"#
            )),
            Some(UiMessage::SetToggle {
                toggle: SettingToggle::NotifyTranslationText,
                enabled: true
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"assign_hotkey","slot":"quit","keys":"Ctrl+Alt+KeyQ"}"#
            )),
            Some(UiMessage::AssignHotkey {
                slot: HotkeySlot::Quit,
                keys: "Ctrl+Alt+KeyQ".to_owned()
            })
        );
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"open_document","document":"third-party-notices"}"#
            )),
            Some(UiMessage::OpenDocument {
                document: BundledDocument::ThirdPartyNotices
            })
        );
        assert_eq!(
            parse(&request(page, r#"{"cmd":"open_link","link":"cc-by-sa"}"#)),
            Some(UiMessage::OpenLink {
                link: ExternalLink::CcBySa
            })
        );
        // 決まったページ以外は開かせない
        assert_eq!(
            parse(&request(
                page,
                r#"{"cmd":"open_link","link":"https://example.com/"}"#
            )),
            None
        );
    }

    /// 壊れた JSON や知らない操作は捨てること
    #[test]
    fn parse_rejects_malformed_messages() {
        let page = "http://lokutrans.localhost/index.html";
        assert_eq!(parse(&request(page, "not json")), None);
        assert_eq!(parse(&request(page, r#"{"cmd":"format_disk"}"#)), None);
        assert_eq!(parse(&request(page, r#"{"cmd":"translate"}"#)), None);
    }

    /// 埋め込んだ画面以外から届いた操作は捨てること
    #[test]
    fn parse_rejects_foreign_origin() {
        assert_eq!(
            parse(&request("https://example.com/", r#"{"cmd":"ready"}"#)),
            None
        );
    }
}
