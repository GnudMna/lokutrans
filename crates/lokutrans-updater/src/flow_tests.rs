//! アプリ更新: ローカル HTTP サーバ経由の確認 → ダウンロード検証 → インストールの準備
//!
//! モックサーバで GitHub API とアセット DL を再現し、成功・失敗経路を通す

use std::fs;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use minisign::{KeyAlgorithm, KeyPair};
use sha2::{Digest, Sha256};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::check::check_for_update_at;
use super::digest::to_hex;
use super::error::UpdateError;
use super::mock::MockReleaseServer;
use super::prepare::prepare_update_at;
use super::signature::{expected_trusted_comment, signature_asset_name};
use super::types::{PreparedPackage, UpdateCheckOutcome, UpdatePackageKind};

static CASE_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_version() -> String {
    let n = CASE_SEQ.fetch_add(1, Ordering::SeqCst);
    format!("99.0.{n}")
}

fn portable_asset_name(version: &str) -> String {
    format!(
        "lokutrans-{version}-{}-pc-windows-msvc-portable.zip",
        std::env::consts::ARCH
    )
}

fn msi_asset_name(version: &str) -> String {
    format!("lokutrans-{version}-{}.msi", std::env::consts::ARCH)
}

fn cleanup_update_work_dir(version: &str) {
    let dir = std::env::temp_dir()
        .join(super::UPDATE_WORK_DIR_NAME)
        .join(version);
    let _ = fs::remove_dir_all(dir);
}

fn sha256_hex(bytes: &[u8]) -> String {
    to_hex(Sha256::digest(bytes).as_slice())
}

fn build_portable_zip_fixture(marker: &[u8]) -> (Vec<u8>, String, u64) {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer
            .start_file("pkg/PORTABLE.txt", options)
            .expect("zip start");
        writer.write_all(marker).expect("zip write");
        writer.finish().expect("zip finish");
    }
    let bytes = cursor.into_inner();
    let digest = sha256_hex(&bytes);
    let size = bytes.len() as u64;
    (bytes, digest, size)
}

fn release_api_json(tag: &str, asset_name: &str, size: u64, digest: Option<&str>) -> String {
    let digest_field = match digest {
        Some(value) => format!(r#","digest":"{value}""#),
        None => String::new(),
    };
    format!(
        r#"{{"tag_name":"{tag}","assets":[{{"name":"{asset_name}","size":{size}{digest_field}}}]}}"#
    )
}

fn downloaded_archive_path(version: &str, asset_name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(super::UPDATE_WORK_DIR_NAME)
        .join(version)
        .join(asset_name)
}

/// テスト全体で共有するリリース署名鍵ペアを返す
fn signing_key_pair() -> &'static KeyPair {
    static KEY_PAIR: OnceLock<KeyPair> = OnceLock::new();
    KEY_PAIR.get_or_init(|| {
        KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).expect("keypair")
    })
}

/// 署名検証で信頼する公開鍵 (Base64) を返す
fn trusted_key() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| signing_key_pair().pk.to_base64())
}

/// 指定鍵・信頼コメントで minisign 署名ファイルの内容を作る
fn sign_with(key_pair: &KeyPair, body: &[u8], trusted_comment: &str) -> Vec<u8> {
    minisign::sign(
        Some(&key_pair.pk),
        &key_pair.sk,
        Cursor::new(body),
        Some(trusted_comment),
        None,
    )
    .expect("sign")
    .into_string()
    .into_bytes()
}

/// リリース手順と同じ形式の署名をモックサーバへ載せる
fn publish_signature(
    server: &MockReleaseServer,
    tag: &str,
    version: &str,
    asset_name: &str,
    body: &[u8],
) {
    let comment = expected_trusted_comment(version, asset_name);
    server.set_asset(
        tag,
        &signature_asset_name(asset_name),
        sign_with(signing_key_pair(), body, &comment),
    );
}

/// 正しい digest を持つポータブル ZIP を載せ、更新確認まで進める
///
/// 署名は呼び出し側で用意する
fn check_portable_update(
    server: &MockReleaseServer,
    version: &str,
    asset_name: &str,
    zip_bytes: Vec<u8>,
) -> super::AvailableUpdate {
    let tag = format!("v{version}");
    let digest = sha256_hex(&zip_bytes);
    server.set_release_json(release_api_json(
        &tag,
        asset_name,
        zip_bytes.len() as u64,
        Some(&format!("sha256:{digest}")),
    ));
    server.set_asset(&tag, asset_name, zip_bytes);

    match check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    ) {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    }
}

/// 準備の結果がエラーで、メッセージに `needle` を含むことを確かめる
fn assert_apply_error(apply: Result<PreparedPackage, UpdateError>, needle: &str) {
    match apply {
        Err(err) => {
            let message = err.to_string();
            assert!(message.contains(needle), "想定外のメッセージ: {message}");
        }
        Ok(other) => panic!("想定外の準備結果: {other:?}"),
    }
}

fn apply_for_test(
    update: &super::AvailableUpdate,
    base_url: &str,
) -> Result<PreparedPackage, UpdateError> {
    prepare_update_at(update, base_url, &[trusted_key()], &mut |_| {})
}

/// ローカルサーバで更新確認からポータブル ZIP の展開まで通るようにすること
#[test]
fn update_flow_check_and_apply_portable_zip() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let marker = b"portable-flow-ok";
    let (zip_bytes, digest, size) = build_portable_zip_fixture(marker);

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size,
        Some(&format!("sha256:{digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    server.set_asset(&tag, &asset_name, zip_bytes);

    let check = check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    );
    let update = match check {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    };
    assert_eq!(update.latest_version, version);
    assert_eq!(update.asset_name, asset_name);
    assert_eq!(update.size, size);
    assert_eq!(update.sha256, digest);

    let apply = apply_for_test(&update, server.base_url());
    let path: PathBuf = match apply {
        Ok(PreparedPackage::Portable { source_dir }) => source_dir,
        other => panic!("想定外の準備結果: {other:?}"),
    };
    let content = fs::read_to_string(path.join("PORTABLE.txt")).expect("PORTABLE.txt");
    assert_eq!(content.as_bytes(), marker);

    cleanup_update_work_dir(&version);
}

/// 同一バージョンは `UpToDate` になるようにすること
#[test]
fn update_flow_reports_up_to_date() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, digest, size) = build_portable_zip_fixture(b"up-to-date");

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size,
        Some(&format!("sha256:{digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    server.set_asset(&tag, &asset_name, zip_bytes);

    let outcome = check_for_update_at(
        server.base_url(),
        &version,
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    );
    match outcome {
        UpdateCheckOutcome::UpToDate {
            current_version,
            latest_version,
        } => {
            assert_eq!(current_version, version);
            assert_eq!(latest_version, version);
        }
        other => panic!("想定外: {other:?}"),
    }
}

/// digest 欠落時は確認がエラーになるようにすること
#[test]
fn update_flow_errors_when_digest_missing() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, size) = build_portable_zip_fixture(b"no-digest");

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(&tag, &asset_name, size, None));
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    server.set_asset(&tag, &asset_name, zip_bytes);

    let outcome = check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    );
    match outcome {
        UpdateCheckOutcome::Error { message } => {
            assert!(message.contains("digest"));
        }
        other => panic!("想定外: {other:?}"),
    }
}

/// SHA-256 不一致時は適用せずエラーになるようにすること
#[test]
fn update_flow_rejects_sha256_mismatch_on_apply() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, size) = build_portable_zip_fixture(b"bad-hash");
    let wrong_digest = "0".repeat(64);

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size,
        Some(&format!("sha256:{wrong_digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    server.set_asset(&tag, &asset_name, zip_bytes);

    let update = match check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    ) {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    };

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "SHA-256");

    let archive_path = downloaded_archive_path(&version, &asset_name);
    assert!(
        !archive_path.exists(),
        "検証失敗時はダウンロードファイルを残さない"
    );

    cleanup_update_work_dir(&version);
}

/// サイズ不一致時は適用せずエラーになるようにすること
#[test]
fn update_flow_rejects_size_mismatch_on_apply() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, digest, size) = build_portable_zip_fixture(b"bad-size");
    assert!(size > 1);

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size + 1,
        Some(&format!("sha256:{digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    server.set_asset(&tag, &asset_name, zip_bytes);

    let update = match check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    ) {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    };
    assert_eq!(update.size, size + 1);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "サイズ");

    cleanup_update_work_dir(&version);
}

/// 応答本文が宣言サイズを超える場合は途中で打ち切り適用しないようにすること
#[test]
fn update_flow_aborts_download_when_body_exceeds_declared_size() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, digest, size) = build_portable_zip_fixture(b"oversized-body");
    assert!(size > 1);

    let mut oversized = zip_bytes;
    oversized.extend_from_slice(&[0u8; 4096]);

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size,
        Some(&format!("sha256:{digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, &oversized);
    server.set_asset(&tag, &asset_name, oversized);

    let update = match check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    ) {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    };
    assert_eq!(update.size, size);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "サイズ");

    let archive_path = std::env::temp_dir()
        .join(super::UPDATE_WORK_DIR_NAME)
        .join(&version)
        .join(&asset_name);
    assert!(
        !archive_path.exists(),
        "打ち切り時はダウンロードファイルを残さない"
    );

    cleanup_update_work_dir(&version);
}

/// 最新リリースの照会が 404 のとき確認がエラーになるようにすること
#[test]
fn update_flow_errors_when_release_missing() {
    let server = MockReleaseServer::start();
    server.set_release_error(404);

    let outcome = check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::PortableZip,
        std::env::consts::ARCH,
    );
    match outcome {
        UpdateCheckOutcome::Error { message } => {
            assert!(message.contains("HTTP 404"), "{message}");
        }
        other => panic!("想定外: {other:?}"),
    }
}

/// GitHub API の回数制限で拒否されたとき、時間をおくよう案内するエラーになるようにすること
#[test]
fn update_flow_reports_rate_limit() {
    for status in [403, 429] {
        let server = MockReleaseServer::start();
        server.set_release_error(status);

        let outcome = check_for_update_at(
            server.base_url(),
            "0.1.0",
            UpdatePackageKind::PortableZip,
            std::env::consts::ARCH,
        );
        match outcome {
            UpdateCheckOutcome::Error { message } => {
                assert!(message.contains(&status.to_string()), "{message}");
                assert!(message.contains("時間をおいて"), "{message}");
            }
            other => panic!("想定外: {other:?}"),
        }
    }
}

/// MSI アセットはダウンロード検証を通したファイルをそのまま返すこと
#[test]
fn update_flow_check_and_verify_msi_without_launch() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = msi_asset_name(&version);
    let payload = b"fake-msi-payload";
    let digest = sha256_hex(payload);
    let size = payload.len() as u64;

    let server = MockReleaseServer::start();
    server.set_release_json(release_api_json(
        &tag,
        &asset_name,
        size,
        Some(&format!("sha256:{digest}")),
    ));
    publish_signature(&server, &tag, &version, &asset_name, payload);
    server.set_asset(&tag, &asset_name, payload.to_vec());

    let update = match check_for_update_at(
        server.base_url(),
        "0.1.0",
        UpdatePackageKind::Msi,
        std::env::consts::ARCH,
    ) {
        UpdateCheckOutcome::Available(update) => update,
        other => panic!("想定外の確認結果: {other:?}"),
    };

    let apply = apply_for_test(&update, server.base_url());
    let archive = match apply {
        Ok(PreparedPackage::Msi { path }) => path,
        other => panic!("想定外の準備結果: {other:?}"),
    };

    let archive_path = std::env::temp_dir()
        .join(super::UPDATE_WORK_DIR_NAME)
        .join(&version)
        .join(&asset_name);
    assert_eq!(archive, archive_path);
    assert_eq!(fs::read(&archive_path).expect("msi bytes"), payload);

    cleanup_update_work_dir(&version);
}

/// 署名ファイルが無いときはアセットを取得せずエラーになるようにすること
#[test]
fn update_flow_rejects_missing_signature() {
    let version = unique_version();
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, _size) = build_portable_zip_fixture(b"no-signature");

    let server = MockReleaseServer::start();
    let update = check_portable_update(&server, &version, &asset_name, zip_bytes);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "署名の取得");
    assert!(!downloaded_archive_path(&version, &asset_name).exists());

    cleanup_update_work_dir(&version);
}

/// 信頼しない鍵の署名ではアセットを適用せず削除すること
#[test]
fn update_flow_rejects_signature_from_untrusted_key() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, _size) = build_portable_zip_fixture(b"untrusted-signer");

    let server = MockReleaseServer::start();
    let attacker = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).expect("keypair");
    let comment = expected_trusted_comment(&version, &asset_name);
    server.set_asset(
        &tag,
        &signature_asset_name(&asset_name),
        sign_with(&attacker, &zip_bytes, &comment),
    );
    let update = check_portable_update(&server, &version, &asset_name, zip_bytes);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "信頼された鍵");
    assert!(!downloaded_archive_path(&version, &asset_name).exists());

    cleanup_update_work_dir(&version);
}

/// digest が一致しても署名と内容が合わなければ適用しないこと
///
/// リリース情報とアセットの両方を差し替えられた場合を想定する
#[test]
fn update_flow_rejects_asset_replaced_with_matching_digest() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (original, _digest, _size) = build_portable_zip_fixture(b"original");
    let (replaced, _digest, _size) = build_portable_zip_fixture(b"replaced-by-attacker");

    let server = MockReleaseServer::start();
    publish_signature(&server, &tag, &version, &asset_name, &original);
    // digest は差し替え後のアセットに合わせるため SHA-256 検証は通る
    let update = check_portable_update(&server, &version, &asset_name, replaced);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "署名検証");
    assert!(!downloaded_archive_path(&version, &asset_name).exists());

    cleanup_update_work_dir(&version);
}

/// 古い版の正規署名付きアセットを新しい版として配られても適用しないこと
#[test]
fn update_flow_rejects_signature_for_other_version() {
    let old_version = unique_version();
    let version = unique_version();
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, _size) = build_portable_zip_fixture(b"rollback");

    let server = MockReleaseServer::start();
    // 旧版として署名された内容を新しいタグ・アセット名で配る
    let comment = expected_trusted_comment(&old_version, &portable_asset_name(&old_version));
    server.set_asset(
        &format!("v{version}"),
        &signature_asset_name(&asset_name),
        sign_with(signing_key_pair(), &zip_bytes, &comment),
    );
    let update = check_portable_update(&server, &version, &asset_name, zip_bytes);

    let apply = apply_for_test(&update, server.base_url());
    assert_apply_error(apply, "一致しない");
    assert!(!downloaded_archive_path(&version, &asset_name).exists());

    cleanup_update_work_dir(&version);
}

/// 信頼する公開鍵が無いビルドでは更新を適用しないこと
#[test]
fn update_flow_rejects_when_no_trusted_key() {
    let version = unique_version();
    let tag = format!("v{version}");
    let asset_name = portable_asset_name(&version);
    let (zip_bytes, _digest, _size) = build_portable_zip_fixture(b"no-trusted-key");

    let server = MockReleaseServer::start();
    publish_signature(&server, &tag, &version, &asset_name, &zip_bytes);
    let update = check_portable_update(&server, &version, &asset_name, zip_bytes);

    let apply = prepare_update_at(&update, server.base_url(), &[], &mut |_| {});
    assert_apply_error(apply, "公開鍵");
    assert!(!downloaded_archive_path(&version, &asset_name).exists());

    cleanup_update_work_dir(&version);
}
