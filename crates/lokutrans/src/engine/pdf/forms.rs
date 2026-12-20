//! フォーム `XObject` の中の文字の扱い
//!
//! `PDFium` はフォームの中のオブジェクトを消しても保存結果へ反映しないため、`lopdf` で内容を書き換える
//! 同じフォームは複数の箇所から呼べるので、書き換える呼び出しごとに複製する

use std::collections::{BTreeMap, BTreeSet};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use super::content::{self, Operand, Operation};
use super::extract::Rect;

// ======================================================================
// 定数
// ======================================================================

/// たどるフォームの入れ子の上限 (循環で止まらなくする)
const MAX_DEPTH: usize = 8;
/// 1 ページでたどるフォームの呼び出しの上限 (呼び出しが指数的に増える PDF で固まらなくする)
const MAX_CALLS: usize = 10_000;
/// 1 ページの走査で解析する内容の合計の上限
const MAX_SCAN_BYTES: usize = 256 * 1024 * 1024;
/// 展開したストリーム 1 つの大きさの上限
const MAX_STREAM: usize = 64 * 1024 * 1024;
/// 複製したフォームに付ける名前の接頭辞
const NAME_PREFIX: &str = "LtForm";
/// 単位行列
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

// ======================================================================
// 型
// ======================================================================

/// PDF の変換行列 `a b c d e f`
pub(crate) type Matrix = [f32; 6];

/// フォームの呼び出し 1 回分
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FormUse {
    /// 中身が見える範囲 (ページ座標)
    pub clip: Rect,
    /// 直下の文字のオブジェクト数
    pub texts: usize,
    /// 直下のフォームの呼び出し (内容の順)
    pub forms: Vec<FormUse>,
}

/// フォームの中の文字 1 つの場所
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FormText {
    /// ページから順にたどるフォームの呼び出しの番号
    pub path: Vec<usize>,
    /// フォームの中の文字の番号
    pub text: usize,
}

/// 1 ページの走査で使える残り
struct Budget {
    calls: usize,
    bytes: usize,
}

/// 書き換える文書
pub(crate) struct FormDocument {
    document: Document,
    pages: Vec<ObjectId>,
    copies: usize,
}

impl FormUse {
    /// `PDFium` が数えた子の数と一致するか
    ///
    /// 一致しないフォームは、消す命令を取り違えるので触らない
    pub(crate) fn matches(&self, texts: usize, forms: usize) -> bool {
        self.texts == texts && self.forms.len() == forms
    }
}

/// ストリームから呼ぶフォーム
struct Call {
    /// `Do` の命令
    operation: Operation,
    /// フォームのオブジェクト
    id: ObjectId,
    /// 呼び出し時点の行列 (フォームの `/Matrix` を含む)
    matrix: Matrix,
    /// 呼び出し時点の文字の描画モード
    mode: u8,
}

// ======================================================================
// 関数
// ======================================================================

/// `inner` を適用してから `outer` を適用する行列を返す
pub(crate) fn concat(inner: Matrix, outer: Matrix) -> Matrix {
    let turn = |x: f32, y: f32| (x * outer[0] + y * outer[2], x * outer[1] + y * outer[3]);
    let across = turn(inner[0], inner[1]);
    let up = turn(inner[2], inner[3]);
    let origin = turn(inner[4], inner[5]);
    [
        across.0,
        across.1,
        up.0,
        up.1,
        origin.0 + outer[4],
        origin.1 + outer[5],
    ]
}

/// 行列で写した矩形を囲む矩形を返す
fn map_rect(rect: Rect, matrix: Matrix) -> Rect {
    let corners = [
        (rect.left, rect.bottom),
        (rect.right, rect.bottom),
        (rect.left, rect.top),
        (rect.right, rect.top),
    ]
    .map(|(x, y)| {
        (
            matrix[0] * x + matrix[2] * y + matrix[4],
            matrix[1] * x + matrix[3] * y + matrix[5],
        )
    });
    let mut bounds = Rect {
        left: corners[0].0,
        bottom: corners[0].1,
        right: corners[0].0,
        top: corners[0].1,
    };
    for (x, y) in corners {
        bounds = bounds.union(Rect {
            left: x,
            bottom: y,
            right: x,
            top: y,
        });
    }
    bounds
}

fn intersect(first: Rect, second: Rect) -> Rect {
    Rect {
        left: first.left.max(second.left),
        bottom: first.bottom.max(second.bottom),
        right: first.right.min(second.right),
        top: first.top.min(second.top),
    }
}

impl FormDocument {
    /// 文書を読み込む
    ///
    /// # Arguments
    /// * `bytes` - PDF の内容
    ///
    /// # Returns
    /// * `Option<Self>` - 読めない、または暗号化されている場合は `None`
    pub(crate) fn open(bytes: &[u8]) -> Option<Self> {
        let document = match Document::load_mem(bytes) {
            Ok(document) => document,
            Err(error) => {
                log::warn!("フォーム内の文字を扱えません: {error}");
                return None;
            }
        };
        if document.is_encrypted() || document.was_encrypted() {
            return None;
        }
        let pages = document.get_pages().values().copied().collect();
        Some(Self {
            document,
            pages,
            copies: 0,
        })
    }

    /// ページから呼ぶフォームを調べる
    ///
    /// # Arguments
    /// * `page` - ページ番号 (0 始まり)
    ///
    /// # Returns
    /// * `Vec<FormUse>` - 内容の順の呼び出し。内容を読めない、または上限を超える場合は空
    pub(crate) fn scan(&self, page: usize) -> Vec<FormUse> {
        let Some((content, resources)) = self.page_parts(page) else {
            return Vec::new();
        };
        let whole = Rect {
            left: f32::MIN,
            bottom: f32::MIN,
            right: f32::MAX,
            top: f32::MAX,
        };
        let mut budget = Budget {
            calls: MAX_CALLS,
            bytes: MAX_SCAN_BYTES,
        };
        self.scan_calls(&content, &resources, IDENTITY, whole, 0, &mut budget)
            .unwrap_or_else(|| {
                log::warn!("フォームの呼び出しが多すぎるため、このページのフォームは訳しません");
                Vec::new()
            })
    }

    /// `content` が呼ぶフォームをたどる (上限を超えたら `None`)
    fn scan_calls(
        &self,
        content: &[u8],
        resources: &Dictionary,
        matrix: Matrix,
        clip: Rect,
        depth: usize,
        budget: &mut Budget,
    ) -> Option<Vec<FormUse>> {
        if depth >= MAX_DEPTH {
            return Some(Vec::new());
        }
        self.calls(content, resources, matrix, 0)
            .into_iter()
            .map(|call| {
                budget.calls = budget.calls.checked_sub(1)?;
                let Some((stream, content)) = self.form(call.id) else {
                    return Some(FormUse {
                        clip,
                        texts: 0,
                        forms: Vec::new(),
                    });
                };
                budget.bytes = budget.bytes.checked_sub(content.len())?;
                let clip = self
                    .bbox(&stream.dict)
                    .map_or(clip, |bbox| intersect(clip, map_rect(bbox, call.matrix)));
                let inner = self.form_resources(&stream.dict, resources);
                Some(FormUse {
                    clip,
                    texts: content::parse(&content)
                        .iter()
                        .filter(|operation| operation.shows_text())
                        .count(),
                    forms: self.scan_calls(
                        &content,
                        &inner,
                        call.matrix,
                        clip,
                        depth + 1,
                        budget,
                    )?,
                })
            })
            .collect()
    }

    /// 指定した文字を描かないようにページを書き換える
    ///
    /// # Arguments
    /// * `page` - ページ番号 (0 始まり)
    /// * `targets` - 消す文字
    ///
    /// # Returns
    /// * `Result<(), String>` - 書き換えの成否
    ///
    /// # Errors
    /// ページや呼び出し先を読めない場合は詳細
    pub(crate) fn hide(&mut self, page: usize, targets: &[FormText]) -> Result<(), String> {
        let id = *self.pages.get(page).ok_or("ページがありません")?;
        let (content, mut resources) = self.page_parts(page).ok_or("ページを読めません")?;
        let targets: Vec<(&[usize], usize)> = targets
            .iter()
            .map(|target| (target.path.as_slice(), target.text))
            .collect();
        let content = self.rewrite(&content, &mut resources, &targets, 0)?;
        let stream = self.add_stream(Dictionary::new(), content);
        let page = self
            .document
            .get_object_mut(id)
            .and_then(Object::as_dict_mut)
            .map_err(|error| error.to_string())?;
        page.set("Contents", Object::Reference(stream));
        page.set("Resources", Object::Dictionary(resources));
        Ok(())
    }

    /// `content` が呼ぶフォームのうち対象を複製して書き換え、呼び先を差し替えた内容を返す
    fn rewrite(
        &mut self,
        content: &[u8],
        resources: &mut Dictionary,
        targets: &[(&[usize], usize)],
        mode: u8,
    ) -> Result<Vec<u8>, String> {
        let calls = self.calls(content, resources, IDENTITY, mode);
        let mut below: BTreeMap<usize, Vec<(&[usize], usize)>> = BTreeMap::new();
        for &(path, text) in targets {
            if let Some((&first, rest)) = path.split_first() {
                below.entry(first).or_default().push((rest, text));
            }
        }
        let mut xobjects = self.dictionary(resources, b"XObject");
        let mut out = Vec::with_capacity(content.len());
        let mut copied = 0;
        let mut replaced = BTreeSet::new();
        for (index, targets) in below {
            let call = calls.get(index).ok_or("呼び出し先がありません")?;
            let (stream, form_content) = self.form(call.id).ok_or("フォームを読めません")?;
            let mut dict = stream.dict.clone();
            let mut inner = self.form_resources(&dict, resources);
            let texts = targets
                .iter()
                .filter(|(path, _)| path.is_empty())
                .map(|&(_, text)| text)
                .collect();
            let form_content = content::hide_text(&form_content, &texts, call.mode);
            let form_content = self.rewrite(&form_content, &mut inner, &targets, call.mode)?;
            dict.set("Resources", Object::Dictionary(inner));
            let copy = self.add_stream(dict, form_content);

            self.copies += 1;
            let name = format!("{NAME_PREFIX}{}", self.copies);
            out.extend_from_slice(&content[copied..call.operation.span.start]);
            out.extend_from_slice(format!("/{name} Do").as_bytes());
            copied = call.operation.span.end;
            if let Some(Operand::Name(old)) = call.operation.operands.first() {
                replaced.insert(old.clone());
            }
            xobjects.set(name, Object::Reference(copy));
        }
        out.extend_from_slice(&content[copied..]);
        // 呼ばなくなった元のフォームを資源から外し、原文がファイルに残らないようにする
        let used: BTreeSet<Vec<u8>> = content::parse(&out)
            .into_iter()
            .filter(|operation| operation.operator == b"Do")
            .filter_map(|operation| match operation.operands.into_iter().next() {
                Some(Operand::Name(name)) => Some(name),
                _ => None,
            })
            .collect();
        for name in replaced.difference(&used) {
            xobjects.remove(name);
        }
        resources.set("XObject", Object::Dictionary(xobjects));
        Ok(out)
    }

    /// 書き換えた文書を書き出す
    ///
    /// # Errors
    /// 書き出しに失敗した場合は詳細
    pub(crate) fn save(mut self) -> Result<Vec<u8>, String> {
        self.document.prune_objects();
        let mut out = Vec::new();
        self.document
            .save_to(&mut out)
            .map_err(|error| error.to_string())?;
        Ok(out)
    }

    fn add_stream(&mut self, mut dict: Dictionary, content: Vec<u8>) -> ObjectId {
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        let mut stream = Stream::new(dict, content);
        if let Err(error) = stream.compress() {
            log::warn!("ストリームを圧縮できません: {error}");
        }
        self.document.add_object(Object::Stream(stream))
    }

    /// `content` が呼ぶフォームを内容の順に返す
    fn calls(
        &self,
        content: &[u8],
        resources: &Dictionary,
        base: Matrix,
        inherited_mode: u8,
    ) -> Vec<Call> {
        let xobjects = self.dictionary(resources, b"XObject");
        let mut matrix = base;
        let mut mode = inherited_mode;
        let mut saved = Vec::new();
        let mut calls = Vec::new();
        for operation in content::parse(content) {
            match operation.operator.as_slice() {
                b"q" => saved.push((matrix, mode)),
                b"Q" => (matrix, mode) = saved.pop().unwrap_or((matrix, mode)),
                b"cm" => {
                    if let Some(next) = operation.numbers::<6>() {
                        matrix = concat(next, matrix);
                    }
                }
                b"Tr" => {
                    if let Some([value]) = operation.numbers::<1>() {
                        mode = (0..=7_u8)
                            .find(|&mode| (f32::from(mode) - value).abs() < 0.5)
                            .unwrap_or(0);
                    }
                }
                b"Do" => {
                    let Some(Operand::Name(name)) = operation.operands.first() else {
                        continue;
                    };
                    let Ok(id) = xobjects.get(name).and_then(Object::as_reference) else {
                        continue;
                    };
                    let Ok(stream) = self.document.get_object(id).and_then(Object::as_stream)
                    else {
                        continue;
                    };
                    let is_form = stream
                        .dict
                        .get(b"Subtype")
                        .and_then(Object::as_name)
                        .is_ok_and(|subtype| subtype == b"Form");
                    if is_form {
                        let own = self
                            .numbers::<6>(&stream.dict, b"Matrix")
                            .unwrap_or(IDENTITY);
                        calls.push(Call {
                            matrix: concat(own, matrix),
                            operation,
                            id,
                            mode,
                        });
                    }
                }
                _ => {}
            }
        }
        calls
    }

    /// フォームのストリームと展開した内容を返す
    fn form(&self, id: ObjectId) -> Option<(&Stream, Vec<u8>)> {
        let stream = self
            .document
            .get_object(id)
            .and_then(Object::as_stream)
            .ok()?;
        let content = stream.get_plain_content_with_limit(MAX_STREAM).ok()?;
        Some((stream, content))
    }

    /// フォームの資源を返す (持たなければ呼び出し元の資源)
    fn form_resources(&self, form: &Dictionary, parent: &Dictionary) -> Dictionary {
        if form.has(b"Resources") {
            self.dictionary(form, b"Resources")
        } else {
            parent.clone()
        }
    }

    fn bbox(&self, form: &Dictionary) -> Option<Rect> {
        let [x0, y0, x1, y1] = self.numbers::<4>(form, b"BBox")?;
        Some(Rect {
            left: x0.min(x1),
            bottom: y0.min(y1),
            right: x0.max(x1),
            top: y0.max(y1),
        })
    }

    /// 参照をたどって数値の配列を読む
    fn numbers<const N: usize>(&self, dict: &Dictionary, key: &[u8]) -> Option<[f32; N]> {
        let (_, array) = self.document.dereference(dict.get(key).ok()?).ok()?;
        let values: Vec<f32> = array
            .as_array()
            .ok()?
            .iter()
            .filter_map(|value| {
                let (_, value) = self.document.dereference(value).ok()?;
                value.as_float().ok()
            })
            .collect();
        values.try_into().ok()
    }

    /// 参照をたどって辞書を複製する (無ければ空)
    fn dictionary(&self, parent: &Dictionary, key: &[u8]) -> Dictionary {
        parent
            .get(key)
            .and_then(|value| self.document.dereference(value))
            .and_then(|(_, value)| value.as_dict())
            .cloned()
            .unwrap_or_default()
    }

    /// ページの内容と、継承を解決した資源を返す
    fn page_parts(&self, page: usize) -> Option<(Vec<u8>, Dictionary)> {
        let id = *self.pages.get(page)?;
        let mut content = Vec::new();
        for stream in self.document.get_page_contents(id) {
            let stream = self
                .document
                .get_object(stream)
                .and_then(Object::as_stream)
                .ok()?;
            content.extend(stream.get_plain_content_with_limit(MAX_STREAM).ok()?);
            content.push(b'\n');
        }
        let mut node = self.document.get_dictionary(id).ok()?;
        for _ in 0..MAX_DEPTH * 8 {
            if node.has(b"Resources") {
                return Some((content, self.dictionary(node, b"Resources")));
            }
            let parent = node.get(b"Parent").and_then(Object::as_reference).ok()?;
            node = self.document.get_dictionary(parent).ok()?;
        }
        None
    }
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use lopdf::dictionary;

    use super::*;

    impl FormDocument {
        /// 1 ページ目が最初に呼ぶフォームのオブジェクト
        fn scan_target(&self) -> ObjectId {
            let (content, resources) = self.page_parts(0).expect("page");
            self.calls(&content, &resources, IDENTITY, 0)[0].id
        }
    }

    /// 同じフォームを 2 回呼ぶ 1 ページの PDF を作る
    fn shared_form_pdf() -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let form = document.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 20.into()],
                "Resources" => dictionary! {},
            },
            b"BT (hello) Tj ET".to_vec(),
        ));
        let contents = document.add_object(Stream::new(
            dictionary! {},
            b"q 1 0 0 1 10 10 cm /Fm Do Q q 2 0 0 2 10 100 cm /Fm Do Q".to_vec(),
        ));
        let pages = document.new_object_id();
        let page = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "Contents" => contents,
        });
        // 資源は親のページ木から継承する
        document.objects.insert(
            pages,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page.into()],
                "Count" => 1,
                "Resources" => dictionary! { "XObject" => dictionary! { "Fm" => form } },
            }),
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        document.trailer.set("Root", catalog);
        let mut out = Vec::new();
        document.save_to(&mut out).expect("save");
        out
    }

    /// 自分を何度も呼ぶフォームは上限で打ち切り、何も返さないこと
    #[test]
    fn scan_gives_up_on_exploding_forms() {
        let mut document = FormDocument::open(&shared_form_pdf()).expect("open");
        let id = document.scan_target();
        let stream = document
            .document
            .get_object_mut(id)
            .and_then(Object::as_stream_mut)
            .expect("form");
        stream.set_plain_content(b"/Fm Do ".repeat(10));
        stream.dict.set(
            "Resources",
            dictionary! { "XObject" => dictionary! { "Fm" => id } },
        );
        assert_eq!(document.scan(0), []);
    }

    /// 行列は内側から順に適用すること
    #[test]
    fn concat_applies_inner_first() {
        let scale = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
        let shift = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
        assert_eq!(concat(scale, shift), [2.0, 0.0, 0.0, 2.0, 10.0, 20.0]);
        assert_eq!(concat(shift, scale), [2.0, 0.0, 0.0, 2.0, 20.0, 40.0]);
    }

    /// 呼び出しごとの見える範囲と文字数を返すこと
    #[test]
    fn scan_reports_each_use() {
        let forms = FormDocument::open(&shared_form_pdf())
            .expect("open")
            .scan(0);
        assert_eq!(forms.len(), 2);
        assert_eq!(forms[1].texts, 1);
        let expected = Rect {
            left: 10.0,
            bottom: 100.0,
            right: 210.0,
            top: 140.0,
        };
        assert_eq!(forms[1].clip, expected);
    }

    /// 共有するフォームは、指定した呼び出しの文字だけを消すこと
    #[test]
    fn hide_copies_shared_form() {
        let mut document = FormDocument::open(&shared_form_pdf()).expect("open");
        let target = FormText {
            path: vec![1],
            text: 0,
        };
        document.hide(0, &[target]).expect("hide");
        let saved = document.save().expect("save");
        let forms = FormDocument::open(&saved).expect("reopen").scan(0);
        assert_eq!(forms[0].texts, 1);
        assert_eq!(forms[1].texts, 0);
    }
}
