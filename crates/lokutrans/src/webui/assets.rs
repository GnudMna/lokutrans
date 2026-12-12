//! 埋め込んだ画面 (`ui/dist`) の配信
//!
//! WebView2 からの `http://lokutrans.localhost/...` の要求に、build.rs が埋め込んだファイルで応える。
//! 外部への通信は無く、CSP で同じ出どころ以外の読み込みも禁じる

use std::borrow::Cow;

use wry::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use wry::http::{Request, Response, StatusCode};

include!(concat!(env!("OUT_DIR"), "/ui_assets.rs"));

// ======================================================================
// 定数
// ======================================================================

/// 画面を配信する独自プロトコル名。WebView2 では `http://lokutrans.localhost/` になる
pub(super) const SCHEME: &str = "lokutrans";

/// 画面の出どころ (IPC の送り元の確認に使う)
pub(super) const ORIGIN_HOST: &str = "lokutrans.localhost";

/// 翻訳ウィンドウで開くページ
pub(super) const MAIN_URL: &str = "http://lokutrans.localhost/index.html";

/// 画面に付ける CSP。スクリプト・スタイル・画像は埋め込んだファイルだけを許す
/// `base-uri` と `form-action` は `default-src` にフォールバックしないので個別に塞ぐ
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'none'; base-uri 'none'; form-action 'none'";

// ======================================================================
// 関数
// ======================================================================

/// 埋め込んだ画面の URL か
///
/// # Arguments
/// * `url` - 移ろうとしている URL
///
/// # Returns
/// * `bool` - `http://lokutrans.localhost/` 配下なら `true`
pub(super) fn is_embedded_url(url: &str) -> bool {
    url.strip_prefix("http://")
        .and_then(|rest| rest.strip_prefix(ORIGIN_HOST))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// 要求されたパスの埋め込みファイルを返す
///
/// # Arguments
/// * `request` - WebView2 からの要求
///
/// # Returns
/// * `Response<Cow<'static, [u8]>>` - 見つかれば中身と MIME 型、無ければ 404
pub(super) fn respond(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let Some((mime, body)) = find(path) else {
        log::warn!("画面のファイルが見つかりません: {path}");
        return status_only(StatusCode::NOT_FOUND);
    };
    Response::builder()
        .header(CONTENT_TYPE, mime)
        .header(CONTENT_SECURITY_POLICY, CSP)
        .header(CACHE_CONTROL, "no-store")
        .body(Cow::Borrowed(body))
        .unwrap_or_else(|_| status_only(StatusCode::INTERNAL_SERVER_ERROR))
}

/// 埋め込みファイルを配信パスで探す
///
/// # Arguments
/// * `path` - 先頭の `/` を除いた配信パス
///
/// # Returns
/// * `Option<(&'static str, &'static [u8])>` - MIME 型と中身
fn find(path: &str) -> Option<(&'static str, &'static [u8])> {
    UI_ASSETS
        .iter()
        .find(|(served, _, _)| *served == path)
        .map(|(_, mime, body)| (*mime, *body))
}

/// 本文の無い応答を作る
///
/// # Arguments
/// * `status` - 状態コード
///
/// # Returns
/// * `Response<Cow<'static, [u8]>>` - 空の本文の応答
fn status_only(status: StatusCode) -> Response<Cow<'static, [u8]>> {
    let mut response = Response::new(Cow::Borrowed(&[][..]));
    *response.status_mut() = status;
    response
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use wry::http::HeaderValue;

    use super::*;

    fn get(uri: &str) -> Response<Cow<'static, [u8]>> {
        let request = Request::builder()
            .uri(uri)
            .body(Vec::new())
            .expect("request");
        respond(&request)
    }

    /// ルートへの要求に index.html を CSP 付きで返すこと
    #[test]
    fn root_serves_index_with_csp() {
        let response = get("http://lokutrans.localhost/");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(CONTENT_TYPE),
            Some(&HeaderValue::from_static("text/html; charset=utf-8"))
        );
        assert!(response.headers().contains_key(CONTENT_SECURITY_POLICY));
        assert!(!response.body().is_empty());
    }

    /// 埋め込んでいないパスには 404 を返すこと
    #[test]
    fn unknown_path_is_not_found() {
        let response = get("http://lokutrans.localhost/../Cargo.toml");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let response = get("http://lokutrans.localhost/missing.js");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    /// ページの URL が配信のホストを指し、埋め込んだファイルがあること
    #[test]
    fn page_url_points_at_embedded_file() {
        assert!(ORIGIN_HOST.starts_with(SCHEME));
        assert!(is_embedded_url(MAIN_URL));
        // 似た名前のホストや別のプロトコルは埋め込んだ画面ではない
        assert!(!is_embedded_url("http://lokutrans.localhost.example.com/"));
        assert!(!is_embedded_url("https://lokutrans.localhost/index.html"));
        assert!(!is_embedded_url("file:///C:/Users/a.txt"));
        assert!(MAIN_URL.starts_with(&format!("http://{ORIGIN_HOST}/")));
        assert_eq!(get(MAIN_URL).status(), StatusCode::OK);
    }
}
