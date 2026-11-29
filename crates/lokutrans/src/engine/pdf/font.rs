//! 訳文に使うフォントの選択・計測・サブセット化
//!
//! Windows 同梱のフォントから埋め込みが許されるものを候補順に調べ、文字ごとに最初にグリフを持つ書体を使う
//! 使う文字だけを残したフォントを書体ごとに作り、PDF には文書ごとの小さなフォントとして埋め込む

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use allsorts::binary::read::ReadScope;
use allsorts::font::{Font, MatchingPresentation};
use allsorts::font_data::{DynamicFontTableProvider, FontData};
use allsorts::subset::{CmapTarget, SubsetProfile, subset};
use allsorts::tables::FontTableProvider;
use allsorts::tag;

use super::typeset::Measure;
use crate::error::PdfError;

// ======================================================================
// 定数
// ======================================================================

/// 候補フォント
struct Candidate {
    /// 標準のファイル名
    regular: &'static str,
    /// 太字のファイル名 (無ければ標準を太字にも使う)
    bold: Option<&'static str>,
    /// TTC 内の番号
    index: u32,
}

/// 候補フォントを優先順に並べたもの
///
/// 先頭の使える書体を基本とし、グリフが無い文字だけ後ろの書体で補う
/// BIZ UD は OFL。1 番はプロポーショナルの BIZ UDPゴシック
const CANDIDATES: [Candidate; 8] = [
    Candidate {
        regular: "BIZ-UDGothicR.ttc",
        bold: Some("BIZ-UDGothicB.ttc"),
        index: 1,
    },
    Candidate {
        regular: "YuGothR.ttc",
        bold: Some("YuGothB.ttc"),
        index: 0,
    },
    Candidate {
        regular: "meiryo.ttc",
        bold: Some("meiryob.ttc"),
        index: 0,
    },
    // 以降は和文書体に無い欧文の拡張・記号・ハングル・簡体字を補う
    Candidate {
        regular: "segoeui.ttf",
        bold: Some("segoeuib.ttf"),
        index: 0,
    },
    Candidate {
        regular: "seguisym.ttf",
        bold: None,
        index: 0,
    },
    Candidate {
        regular: "msgothic.ttc",
        bold: None,
        index: 0,
    },
    Candidate {
        regular: "malgun.ttf",
        bold: Some("malgunbd.ttf"),
        index: 0,
    },
    Candidate {
        regular: "msyh.ttc",
        bold: Some("msyhbd.ttc"),
        index: 0,
    },
];
/// OS/2 テーブル内の `fsType` の位置
const FS_TYPE_OFFSET: usize = 8;
/// `fsType` の埋め込み許可を表す下位 4 ビット
const FS_TYPE_LICENSE_MASK: u16 = 0x000F;
/// `fsType` の「埋め込み禁止」
const FS_TYPE_RESTRICTED: u16 = 0x0002;
/// `fsType` の「サブセット禁止」
const FS_TYPE_NO_SUBSETTING: u16 = 0x0100;
/// `fsType` の「ビットマップのみ」
const FS_TYPE_BITMAP_ONLY: u16 = 0x0200;

// ======================================================================
// 型
// ======================================================================

/// 太さ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Weight {
    /// 標準
    Regular,
    /// 太字
    Bold,
}

/// 読み込んだフォントファイル 1 書体分
pub(crate) struct FontSource {
    /// フォントファイルの中身
    data: Vec<u8>,
    /// TTC 内の番号
    index: u32,
}

/// 訳文に使う書体の候補を置いたフォルダ
pub(crate) struct FontStack {
    /// フォントフォルダ
    dir: PathBuf,
}

/// 文書で実際に使う書体と、そこから使うグリフ
struct Face {
    /// 書体
    source: FontSource,
    /// 使う文字のグリフ番号 (`.notdef` を含む)
    glyphs: BTreeSet<u16>,
}

/// 使う文字の送り幅と、文字ごとの書体
pub(crate) struct Metrics {
    /// 文書で使う書体 (0 番が基本。どの書体にもグリフが無い文字は 0 番の `.notdef` で描く)
    faces: Vec<Face>,
    /// 文字ごとの書体の番号と 1pt あたりの送り幅
    advances: HashMap<char, (usize, f32)>,
    /// どの書体にもグリフが無い文字の送り幅 (全角相当)
    fallback: f32,
}

impl Measure for Metrics {
    fn advance(&self, ch: char) -> f32 {
        self.advances
            .get(&ch)
            .map_or(self.fallback, |&(_, advance)| advance)
    }
}

// ======================================================================
// 関数
// ======================================================================

impl Metrics {
    /// 文字列を同じ書体が続く範囲に分ける
    ///
    /// # Arguments
    /// * `self` - 計測結果
    /// * `text` - 文字列
    ///
    /// # Returns
    /// * `Vec<(usize, &str)>` - 書体の番号と、その書体で描く部分
    #[must_use]
    pub(crate) fn runs<'a>(&self, text: &'a str) -> Vec<(usize, &'a str)> {
        let mut runs = Vec::new();
        let mut start = 0;
        let mut current: Option<usize> = None;
        for (offset, ch) in text.char_indices() {
            let face = self.advances.get(&ch).map_or(0, |&(face, _)| face);
            if current != Some(face) {
                if let Some(previous) = current {
                    runs.push((previous, &text[start..offset]));
                }
                start = offset;
                current = Some(face);
            }
        }
        if let Some(face) = current {
            runs.push((face, &text[start..]));
        }
        runs
    }

    /// 使うグリフだけを残したフォントを書体ごとに作る
    ///
    /// # Arguments
    /// * `self` - 計測結果
    ///
    /// # Returns
    /// * `Result<Vec<Vec<u8>>, PdfError>` - `runs` の書体の番号と同じ並びの、Unicode の cmap を持つ TrueType フォント
    ///
    /// # Errors
    /// 解析またはサブセット化に失敗した場合
    pub(crate) fn subsets(&self) -> Result<Vec<Vec<u8>>, PdfError> {
        self.faces
            .iter()
            .map(|face| face.source.subset(&face.glyphs))
            .collect()
    }
}

impl Candidate {
    /// 太さに合うファイルを読み、埋め込める書体なら返す
    fn load(&self, dir: &Path, weight: Weight) -> Option<FontSource> {
        let name = match weight {
            Weight::Regular => self.regular,
            Weight::Bold => self.bold.unwrap_or(self.regular),
        };
        FontSource::load(&dir.join(name), self.index)
    }
}

impl FontStack {
    /// Windows のフォントフォルダの書体を使う
    ///
    /// # Returns
    /// * `Self` - 書体の候補
    #[must_use]
    pub(crate) fn system() -> Self {
        Self::from_dir(fonts_dir())
    }

    /// 指定フォルダの書体を使う
    ///
    /// # Arguments
    /// * `dir` - フォントフォルダ
    ///
    /// # Returns
    /// * `Self` - 書体の候補
    #[must_use]
    pub(crate) const fn from_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// 文字の並びに使う書体を選び、送り幅とグリフ番号を集める
    ///
    /// 候補を優先順に調べ、最初の使える書体を基本にする
    /// 基本の書体にグリフが無い文字は、後ろの候補のうち最初にグリフを持つ書体で描く
    ///
    /// # Arguments
    /// * `self` - 書体の候補
    /// * `weight` - 太さ
    /// * `chars` - 使う文字
    ///
    /// # Returns
    /// * `Result<Metrics, PdfError>` - 使う書体・送り幅・グリフ番号
    ///
    /// # Errors
    /// 候補のフォントが 1 つも使えない場合は `FontMissing`、基本の書体を解析できない場合は `Font`
    pub(crate) fn metrics(
        &self,
        weight: Weight,
        chars: impl Iterator<Item = char>,
    ) -> Result<Metrics, PdfError> {
        // 制御文字は描かないので、書体を探して候補を読み尽くさないようにする
        let mut pending: BTreeSet<char> = chars.filter(|ch| !ch.is_control()).collect();
        let mut faces: Vec<Face> = Vec::new();
        let mut advances = HashMap::new();
        for candidate in &CANDIDATES {
            if !faces.is_empty() && pending.is_empty() {
                break;
            }
            let Some(source) = candidate.load(&self.dir, weight) else {
                continue;
            };
            let found = match source.lookup(&pending) {
                Ok(found) => found,
                Err(error) if faces.is_empty() => return Err(error),
                Err(_) => continue,
            };
            // 基本の書体は文字が無くても残し、後ろの書体は文字を受け持つときだけ使う
            if !faces.is_empty() && found.is_empty() {
                continue;
            }
            let number = faces.len();
            let mut glyphs = BTreeSet::from([0_u16]);
            for (ch, glyph, advance) in found {
                pending.remove(&ch);
                glyphs.insert(glyph);
                advances.insert(ch, (number, advance));
            }
            faces.push(Face { source, glyphs });
        }
        if faces.is_empty() {
            return Err(PdfError::FontMissing);
        }
        Ok(Metrics {
            faces,
            advances,
            fallback: 1.0,
        })
    }
}

impl FontSource {
    /// フォントファイルを読み、埋め込める書体なら返す
    ///
    /// # Arguments
    /// * `path` - フォントファイル
    /// * `index` - TTC 内の番号
    ///
    /// # Returns
    /// * `Option<Self>` - 読めない・TrueType でない・埋め込み禁止なら `None`
    pub(crate) fn load(path: &Path, index: u32) -> Option<Self> {
        let source = Self {
            data: fs::read(path).ok()?,
            index,
        };
        let usable = source
            .with_provider(|provider| {
                // 輪郭が glyf でないとサブセット化後の埋め込みを PDFium が扱えない
                let has_glyf = provider.has_table(tag::GLYF);
                let fs_type = provider
                    .table_data(tag::OS_2)
                    .ok()
                    .flatten()
                    .map_or(0, |os2| read_fs_type(&os2));
                Ok(has_glyf && is_embeddable(fs_type))
            })
            .unwrap_or(false);
        usable.then_some(source)
    }

    /// 文字のうちこの書体にグリフがあるものを探す
    ///
    /// # Arguments
    /// * `self` - 書体
    /// * `chars` - 探す文字
    ///
    /// # Returns
    /// * `Result<Vec<(char, u16, f32)>, PdfError>` - 文字・グリフ番号・1pt あたりの送り幅
    ///
    /// # Errors
    /// フォントを解析できない場合
    fn lookup(&self, chars: &BTreeSet<char>) -> Result<Vec<(char, u16, f32)>, PdfError> {
        self.with_provider(|provider| {
            let mut font =
                Font::new(provider).map_err(|error| PdfError::Font(error.to_string()))?;
            let units = f32::from(font.head_table.units_per_em.max(1));
            let mut found = Vec::new();
            for &ch in chars {
                let (glyph, _) =
                    font.lookup_glyph_index(ch, MatchingPresentation::NotRequired, None);
                if glyph == 0 {
                    continue;
                }
                let advance = font.horizontal_advance(glyph).unwrap_or(0);
                found.push((ch, glyph, f32::from(advance) / units));
            }
            Ok(found)
        })
    }

    /// 使うグリフだけを残したフォントを作る
    ///
    /// # Arguments
    /// * `self` - 書体
    /// * `glyphs` - 使うグリフ番号
    ///
    /// # Returns
    /// * `Result<Vec<u8>, PdfError>` - Unicode の cmap を持つ TrueType フォント
    ///
    /// # Errors
    /// 解析またはサブセット化に失敗した場合
    fn subset(&self, glyphs: &BTreeSet<u16>) -> Result<Vec<u8>, PdfError> {
        self.with_provider(|provider| {
            let glyphs: Vec<u16> = glyphs.iter().copied().collect();
            subset(
                &provider,
                &glyphs,
                &SubsetProfile::Minimal,
                CmapTarget::Unicode,
            )
            .map_err(|error| PdfError::Font(error.to_string()))
        })
    }

    /// TTC 内の書体のテーブルを読む口を作って処理を渡す
    fn with_provider<T>(
        &self,
        task: impl FnOnce(DynamicFontTableProvider<'_>) -> Result<T, PdfError>,
    ) -> Result<T, PdfError> {
        let scope = ReadScope::new(&self.data);
        let font = scope
            .read::<FontData<'_>>()
            .map_err(|error| PdfError::Font(error.to_string()))?;
        let index =
            usize::try_from(self.index).map_err(|error| PdfError::Font(error.to_string()))?;
        let provider = font
            .table_provider(index)
            .map_err(|error| PdfError::Font(error.to_string()))?;
        task(provider)
    }
}

/// OS/2 テーブルの `fsType` を読む
fn read_fs_type(os2: &[u8]) -> u16 {
    os2.get(FS_TYPE_OFFSET..FS_TYPE_OFFSET + 2)
        .map_or(0, |bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
}

/// `fsType` が輪郭のサブセット埋め込みを許すか
///
/// 下位 4 ビットは最も緩い指定を採る。「埋め込み禁止」だけのとき、またはサブセット禁止・ビットマップのみのときは使わない
///
/// # Arguments
/// * `fs_type` - OS/2 の `fsType`
///
/// # Returns
/// * `bool` - 埋め込めるなら `true`
#[must_use]
fn is_embeddable(fs_type: u16) -> bool {
    let restricted = fs_type & FS_TYPE_LICENSE_MASK == FS_TYPE_RESTRICTED;
    !restricted && fs_type & (FS_TYPE_NO_SUBSETTING | FS_TYPE_BITMAP_ONLY) == 0
}

/// Windows のフォントフォルダを返す
fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("Fonts")
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;

    /// 書体を持たない計測結果を、文字と書体の対応だけで作る
    fn metrics_of(entries: &[(char, usize, f32)]) -> Metrics {
        Metrics {
            faces: Vec::new(),
            advances: entries
                .iter()
                .map(|&(ch, face, advance)| (ch, (face, advance)))
                .collect(),
            fallback: 1.0,
        }
    }

    /// フォントが 1 つも無いフォルダではフォント無しの失敗にすること
    #[test]
    fn metrics_without_fonts_reports_missing() {
        let guard = TempDir::new("pdf-font-missing");
        let stack = FontStack::from_dir(guard.path().to_path_buf());
        assert!(matches!(
            stack.metrics(Weight::Regular, "訳".chars()),
            Err(PdfError::FontMissing)
        ));
    }

    /// フォントでないファイルは候補にしないこと
    #[test]
    fn load_rejects_non_font_file() {
        let guard = TempDir::new("pdf-font-garbage");
        let path = guard.path().join("BIZ-UDGothicR.ttc");
        fs::write(&path, b"not a font").expect("write");
        assert!(FontSource::load(&path, 1).is_none());
    }

    /// 文字列を書体ごとの範囲に分け、先頭から末尾まで欠けも重なりも無いこと
    #[test]
    fn runs_split_text_by_face() {
        let metrics = metrics_of(&[('訳', 0, 1.0), ('a', 0, 0.5), ('→', 1, 1.0), ('★', 1, 1.0)]);
        assert_eq!(
            metrics.runs("訳a→★a訳"),
            vec![(0, "訳a"), (1, "→★"), (0, "a訳")]
        );
        // どの書体にも無い文字は基本の書体に回す
        assert_eq!(metrics.runs("訳?"), vec![(0, "訳?")]);
        assert_eq!(metrics.runs(""), []);
    }

    /// グリフが無い文字の幅は全角として測ること
    #[test]
    fn advance_of_missing_glyph_is_full_width() {
        let metrics = metrics_of(&[('a', 0, 0.5)]);
        assert!((metrics.advance('a') - 0.5).abs() < f32::EPSILON);
        assert!((metrics.advance('?') - 1.0).abs() < f32::EPSILON);
    }

    /// システムのフォントがあれば、使う文字だけのフォントを作れること
    ///
    /// フォントの無い環境では何もしない
    #[test]
    fn system_font_subsets_used_glyphs() {
        let metrics = match FontStack::system().metrics(Weight::Regular, "訳文 Text".chars()) {
            Ok(metrics) => metrics,
            Err(PdfError::FontMissing) => return,
            Err(error) => panic!("metrics: {error}"),
        };
        assert!(metrics.advance('訳') > 0.5);
        assert!(metrics.advance('T') > 0.1);
        let subsets = metrics.subsets().expect("subset");
        assert_eq!(subsets.len(), metrics.faces.len());
        let subset = &subsets[0];
        assert_ne!(subset.len(), 0);
        // 元の書体より十分小さく、使う文字のグリフを引ける
        assert!(subset.len() < metrics.faces[0].source.data.len() / 10);
        let reparsed = FontSource {
            data: subset.clone(),
            index: 0,
        };
        let found = reparsed.lookup(&BTreeSet::from(['訳'])).expect("reparse");
        assert_eq!(found.len(), 1);
        assert!(found[0].2 > 0.5);
    }

    /// 和文書体に無い文字も、後ろの候補の書体で描いて幅を測れること
    ///
    /// フォントの無い環境では何もしない
    #[test]
    fn system_font_falls_back_for_missing_glyphs() {
        let text = "訳 ★ → ∑ é ñ Ω Я";
        let Ok(metrics) = FontStack::system().metrics(Weight::Regular, text.chars()) else {
            return;
        };
        let runs = metrics.runs(text);
        // 描く範囲を並べ直すと元の文字列に戻る
        let joined: String = runs.iter().map(|&(_, part)| part).collect();
        assert_eq!(joined, text);
        assert!(runs.iter().all(|&(face, _)| face < metrics.faces.len()));
        // 欧文の拡張文字は幅を持つ
        assert!(metrics.advance('é') > 0.1);
        let subsets = metrics.subsets().expect("subset");
        assert_eq!(subsets.len(), metrics.faces.len());
    }

    /// 埋め込み禁止・サブセット禁止・ビットマップのみの書体は使わないこと
    #[test]
    fn is_embeddable_follows_fs_type() {
        assert!(is_embeddable(0x0000));
        assert!(is_embeddable(0x0004));
        assert!(is_embeddable(0x0008));
        // 禁止と編集可が両方立つときは緩い方を採る
        assert!(is_embeddable(0x000A));
        assert!(!is_embeddable(0x0002));
        assert!(!is_embeddable(0x0104));
        assert!(!is_embeddable(0x0204));
        assert_eq!(read_fs_type(&[0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0x04]), 0x0104);
        assert_eq!(read_fs_type(&[0, 0]), 0);
    }
}
