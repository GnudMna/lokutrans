//! 翻訳したファイルの保存先と出力形式
//!
//! PDF・テキスト・HTML で共通の保存先の決め方と、同名のファイルを避ける番号付けをまとめる

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::config::FileLayout;

// ======================================================================
// 定数
// ======================================================================

/// 同名のファイルを避けるときに付ける番号の上限
const MAX_NUMBERED_COPIES: u32 = 9_999;

// ======================================================================
// 型
// ======================================================================

/// 訳したファイルの保存先
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputDestination {
    /// 元のファイルと同じフォルダに `名前.ja.pdf` / `名前.en.pdf` などで保存する (同名があれば番号を付ける)
    BesideInput,
    /// 指定したフォルダへ既定のファイル名で保存する (同名があれば番号を付ける)
    ///
    /// 複数のファイルをまとめて訳すときに、保存先を 1 つのフォルダへそろえるために使う
    Directory(PathBuf),
    /// 指定したパスへ保存する (既存なら上書きする)
    ///
    /// 訳したものと並べたものの両方を保存するときは、訳したものがこのパスになり、
    /// 並べたものは `名前.ja.side-by-side.pdf` のように隣へ保存する (同名があれば番号を付ける)
    Path(PathBuf),
}

impl OutputDestination {
    /// 保存先のパスの既存ファイルを、置き換えてよいか
    ///
    /// 利用者が指定したパスだけが対象で、番号を付けて空きを選んだパスは、決めてから書くまでに
    /// 別のファイルができていても置き換えない
    ///
    /// # Arguments
    /// * `path` - これから書くパス
    ///
    /// # Returns
    /// * `bool` - 利用者が指定したパスそのものなら `true`
    #[must_use]
    pub fn may_replace(&self, path: &Path) -> bool {
        matches!(self, Self::Path(chosen) if chosen == path)
    }
}

/// 訳したファイルの保存先と出力形式
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputSpec {
    /// 保存先
    pub destination: OutputDestination,
    /// 出力形式
    pub layout: FileLayout,
}

/// 保存するファイルのパス
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutputPaths {
    /// 訳文だけのファイル
    pub translated: Option<PathBuf>,
    /// 原文と訳文を並べたファイル (テキストでは交互に置いた対訳)
    pub side_by_side: Option<PathBuf>,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 既存のファイルと重ならない保存先を返す
///
/// `name.ja.pdf` があれば `name.ja (2).pdf`、`name.ja (3).pdf` と番号を上げる
///
/// # Arguments
/// * `path` - 希望の保存先
///
/// # Returns
/// * `PathBuf` - まだ存在しないパス
#[must_use]
pub fn unique_path(path: &Path) -> PathBuf {
    (1_u32..=MAX_NUMBERED_COPIES)
        .map(|number| numbered(path, number))
        .find(|candidate| !candidate.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

/// 番号を付けたパスを返す (1 は元のまま)
///
/// # Arguments
/// * `path` - 元のパス
/// * `number` - 番号
///
/// # Returns
/// * `PathBuf` - `name.ja (2).pdf` のようなパス
#[must_use]
pub fn numbered(path: &Path, number: u32) -> PathBuf {
    if number <= 1 {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let extension = path
        .extension()
        .map_or_else(String::new, |ext| format!(".{}", ext.to_string_lossy()));
    path.with_file_name(format!("{stem} ({number}){extension}"))
}

/// 拡張子を除いたファイル名を返す
///
/// # Arguments
/// * `path` - 元のパス
///
/// # Returns
/// * `Cow<'_, str>` - 名前が取れないときは `translated`
pub(crate) fn stem_or_default(path: &Path) -> Cow<'_, str> {
    path.file_stem()
        .map_or_else(|| "translated".into(), |stem| stem.to_string_lossy())
}

/// 名前の拡張子の前に区切りを挟んだ、隣のパスを返す
///
/// `notes.ja.md` に `bilingual` を挟むと `notes.ja.bilingual.md`
///
/// # Arguments
/// * `path` - 元のパス
/// * `tag` - 挟む区切り
/// * `fallback_extension` - 元のパスに拡張子が無いときに使う拡張子
///
/// # Returns
/// * `PathBuf` - 区切りを挟んだパス (存在の有無は見ない)
pub(crate) fn tagged_path(path: &Path, tag: &str, fallback_extension: &str) -> PathBuf {
    let stem = stem_or_default(path);
    let extension = path
        .extension()
        .map_or_else(|| fallback_extension.into(), |ext| ext.to_string_lossy());
    path.with_file_name(format!("{stem}.{tag}.{extension}"))
}

/// 出力形式と保存先から、保存するファイルのパスを決める
///
/// 元のファイルの隣やフォルダへ保存するときは、どのファイルも重ならない番号をそろえて付ける
/// 指定したパスへ両方を保存するときは、そのパスを訳文にし、並べたファイルは隣へ番号を付けて置く
///
/// # Arguments
/// * `destination` - 保存先
/// * `layout` - 出力形式
/// * `default` - 元のファイルの隣に置くときの訳文の保存先 (`名前.ja.pdf` など)
/// * `side_by_side_path` - 訳文の保存先から、並べたファイルの保存先を作る関数
///
/// # Returns
/// * `OutputPaths` - 出力形式に応じて保存するパス
pub fn resolve_outputs(
    destination: &OutputDestination,
    layout: FileLayout,
    default: &Path,
    side_by_side_path: impl Fn(&Path) -> PathBuf,
) -> OutputPaths {
    match destination {
        OutputDestination::BesideInput => numbered_outputs(default, layout, &side_by_side_path),
        OutputDestination::Directory(dir) => {
            let name = default.file_name().unwrap_or_default();
            numbered_outputs(&dir.join(name), layout, &side_by_side_path)
        }
        OutputDestination::Path(path) => match layout {
            FileLayout::Translated => OutputPaths {
                translated: Some(path.clone()),
                side_by_side: None,
            },
            FileLayout::SideBySide => OutputPaths {
                translated: None,
                side_by_side: Some(path.clone()),
            },
            FileLayout::Both => OutputPaths {
                translated: Some(path.clone()),
                side_by_side: Some(unique_path(&side_by_side_path(path))),
            },
        },
    }
}

/// 番号の上限を超えるまで、条件を満たす最初の番号で `paths_at` を返す
///
/// # Arguments
/// * `paths_at` - 番号から保存先の組を作る関数
/// * `is_free` - 保存先の組がどれも既存のファイルと重ならないか
///
/// # Returns
/// * `T` - 重ならない最初の組。上限まで見つからなければ番号 1 の組
pub fn first_free<T>(paths_at: impl Fn(u32) -> T, is_free: impl Fn(&T) -> bool) -> T {
    (1_u32..=MAX_NUMBERED_COPIES)
        .map(&paths_at)
        .find(|paths| is_free(paths))
        .unwrap_or_else(|| paths_at(1))
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 訳文の希望の保存先から、既存のファイルと重ならない番号をそろえて保存先を決める
fn numbered_outputs(
    base: &Path,
    layout: FileLayout,
    side_by_side_path: &impl Fn(&Path) -> PathBuf,
) -> OutputPaths {
    let paths_at = |number: u32| {
        let translated = numbered(base, number);
        OutputPaths {
            side_by_side: layout
                .writes_side_by_side()
                .then(|| side_by_side_path(&translated)),
            translated: layout.writes_translated().then_some(translated),
        }
    };
    first_free(paths_at, |paths| {
        paths
            .translated
            .iter()
            .chain(&paths.side_by_side)
            .all(|path| !path.exists())
    })
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::TempDir;

    /// 同名のファイルがあれば番号を付けること
    #[test]
    fn unique_path_numbers_existing_files() {
        let guard = TempDir::new("output-unique");
        let path = guard.path().join("spec.ja.pdf");
        assert_eq!(unique_path(&path), path);
        fs::write(&path, b"x").expect("write");
        let second = guard.path().join("spec.ja (2).pdf");
        assert_eq!(unique_path(&path), second);
        fs::write(&second, b"x").expect("write");
        assert_eq!(unique_path(&path), guard.path().join("spec.ja (3).pdf"));
    }

    /// 番号 1 は元のパスのままにし、2 以降は拡張子の前に付けること
    #[test]
    fn numbered_keeps_first_and_inserts_before_extension() {
        let path = Path::new(r"C:\docs\spec.ja.md");
        assert_eq!(numbered(path, 1), path);
        assert_eq!(numbered(path, 2), PathBuf::from(r"C:\docs\spec.ja (2).md"));
    }

    /// 区切りを拡張子の前に挟み、拡張子が無ければ代わりの拡張子を使うこと
    #[test]
    fn tagged_path_inserts_tag_before_extension() {
        assert_eq!(
            tagged_path(Path::new(r"C:\docs\spec.ja.md"), "bilingual", "txt"),
            PathBuf::from(r"C:\docs\spec.ja.bilingual.md")
        );
        assert_eq!(
            tagged_path(Path::new(r"C:\docs\spec"), "bilingual", "txt"),
            PathBuf::from(r"C:\docs\spec.bilingual.txt")
        );
    }

    /// 重ならない最初の組を返し、見つからなければ番号 1 の組を返すこと
    #[test]
    fn first_free_picks_first_unused_number() {
        assert_eq!(first_free(|number| number, |number| *number >= 3), 3);
        assert_eq!(first_free(|number| number, |_| false), 1);
    }
}
