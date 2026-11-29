//! 左右に並べた PDF へ、元の PDF のしおりを付け直す
//!
//! `PDFium` にはしおりを作る API が無いため、書き出した PDF を `lopdf` で読み直して `Outlines` を足す
//! 左右に並べた PDF は元のページと同じ順に 1 枚ずつ並ぶので、しおりの移動先はページ番号のまま使える

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};

// ======================================================================
// 型
// ======================================================================

/// しおりの 1 項目
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutlineItem {
    /// 表示する題
    pub title: String,
    /// 移動先のページ (0 始まり。移動先が無ければ `None`)
    pub page: Option<usize>,
    /// 下の階層
    pub children: Vec<OutlineItem>,
}

// ======================================================================
// 関数
// ======================================================================

/// PDF のバイト列へしおりを足して書き出す
///
/// 項目はすべて閉じた状態で付ける。移動先が範囲外の項目は、移動先なしの見出しとして残す
///
/// # Arguments
/// * `bytes` - しおりのない PDF
/// * `items` - 付けるしおりの最上位の項目
///
/// # Returns
/// * `Result<Vec<u8>, String>` - しおりを足した PDF。項目が無ければ元のまま
///
/// # Errors
/// PDF を読み直せない、または書き出せない場合は詳細
pub(crate) fn attach(bytes: &[u8], items: &[OutlineItem]) -> Result<Vec<u8>, String> {
    if items.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mut doc = Document::load_mem(bytes).map_err(|error| error.to_string())?;
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    let root = doc.new_object_id();
    let level = add_level(&mut doc, items, root, &pages);
    let mut outlines = Dictionary::new();
    outlines.set("Type", Object::Name(b"Outlines".to_vec()));
    outlines.set("First", Object::Reference(level.first));
    outlines.set("Last", Object::Reference(level.last));
    outlines.set("Count", count(items.len(), false));
    doc.set_object(root, Object::Dictionary(outlines));
    doc.catalog_mut()
        .map_err(|error| error.to_string())?
        .set("Outlines", Object::Reference(root));

    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 64);
    doc.save_to(&mut out).map_err(|error| error.to_string())?;
    Ok(out)
}

/// 同じ階層の項目の先頭と末尾、その下に連なる項目の総数
struct Level {
    first: ObjectId,
    last: ObjectId,
    descendants: usize,
}

/// 同じ階層の項目をまとめて文書へ足す
///
/// # Arguments
/// * `doc` - 文書
/// * `items` - 同じ階層の項目 (空でないこと)
/// * `parent` - 1 つ上の項目
/// * `pages` - ページのオブジェクト (ページ順)
///
/// # Returns
/// * `Level` - 先頭・末尾の項目と、この階層以下の項目の総数
fn add_level(
    doc: &mut Document,
    items: &[OutlineItem],
    parent: ObjectId,
    pages: &[ObjectId],
) -> Level {
    // 前後の項目を参照するため、先に番号を決めておく
    let ids: Vec<ObjectId> = items.iter().map(|_| doc.new_object_id()).collect();
    let mut descendants = items.len();
    for (index, item) in items.iter().enumerate() {
        let mut dict = Dictionary::new();
        dict.set("Title", title_string(&item.title));
        dict.set("Parent", Object::Reference(parent));
        if let Some(prev) = index.checked_sub(1).and_then(|prev| ids.get(prev)) {
            dict.set("Prev", Object::Reference(*prev));
        }
        if let Some(next) = ids.get(index + 1) {
            dict.set("Next", Object::Reference(*next));
        }
        if let Some(page) = item.page.and_then(|page| pages.get(page)) {
            dict.set(
                "Dest",
                Object::Array(vec![
                    Object::Reference(*page),
                    Object::Name(b"Fit".to_vec()),
                ]),
            );
        }
        if !item.children.is_empty() {
            let below = add_level(doc, &item.children, ids[index], pages);
            dict.set("First", Object::Reference(below.first));
            dict.set("Last", Object::Reference(below.last));
            dict.set("Count", count(below.descendants, true));
            descendants += below.descendants;
        }
        doc.set_object(ids[index], Object::Dictionary(dict));
    }
    Level {
        first: ids[0],
        last: ids[ids.len() - 1],
        descendants,
    }
}

/// `Count` の値を作る (閉じた項目は負の数)
fn count(total: usize, closed: bool) -> Object {
    let total = i64::try_from(total).unwrap_or(i64::MAX);
    Object::Integer(if closed { -total } else { total })
}

/// 題を UTF-16BE (BOM 付き) の文字列にする
fn title_string(title: &str) -> Object {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in title.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 2 ページだけの最小の PDF を作る
    fn two_page_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..2 {
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            kids.push(Object::Reference(doc.add_object(Object::Dictionary(page))));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(2));
        pages.set("Kids", Object::Array(kids));
        doc.set_object(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).expect("save");
        out
    }

    fn item(title: &str, page: Option<usize>, children: Vec<OutlineItem>) -> OutlineItem {
        OutlineItem {
            title: title.to_owned(),
            page,
            children,
        }
    }

    /// 項目が無ければ PDF をそのまま返すこと
    #[test]
    fn attach_without_items_keeps_bytes() {
        let bytes = two_page_pdf();
        assert_eq!(attach(&bytes, &[]).expect("attach"), bytes);
    }

    /// 付けたしおりの階層・題・移動先のページを読み直せること
    #[test]
    fn attach_writes_nested_outline_with_destinations() {
        let items = vec![
            item(
                "第1章 概要",
                Some(0),
                vec![item("1.1 節", Some(1), Vec::new())],
            ),
            item("付録", Some(9), Vec::new()),
        ];
        let out = attach(&two_page_pdf(), &items).expect("attach");

        let doc = Document::load_mem(&out).expect("load");
        let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
        let catalog = doc.catalog().expect("catalog");
        let root = catalog
            .get(b"Outlines")
            .and_then(Object::as_reference)
            .expect("outlines");
        let root = doc.get_dictionary(root).expect("root dict");
        assert_eq!(
            root.get(b"Count").and_then(Object::as_i64).expect("count"),
            2
        );

        // 最上位の 1 つ目: 題・移動先・下の階層
        let first = root
            .get(b"First")
            .and_then(Object::as_reference)
            .expect("first");
        let first = doc.get_dictionary(first).expect("first dict");
        let title = first.get(b"Title").expect("title");
        assert_eq!(
            title,
            &Object::String(
                [
                    &[0xFE, 0xFF][..],
                    &"第1章 概要"
                        .encode_utf16()
                        .flat_map(u16::to_be_bytes)
                        .collect::<Vec<_>>()
                ]
                .concat(),
                StringFormat::Hexadecimal
            )
        );
        let dest = first.get(b"Dest").and_then(Object::as_array).expect("dest");
        assert_eq!(dest[0], Object::Reference(pages[0]));
        assert_eq!(
            first.get(b"Count").and_then(Object::as_i64).expect("count"),
            -1
        );

        // 下の階層は 2 ページ目へ移動し、親へ戻れる
        let child = first
            .get(b"First")
            .and_then(Object::as_reference)
            .expect("child");
        let child = doc.get_dictionary(child).expect("child dict");
        let dest = child.get(b"Dest").and_then(Object::as_array).expect("dest");
        assert_eq!(dest[0], Object::Reference(pages[1]));

        // 2 つ目は範囲外のページなので移動先を持たない
        let next = first
            .get(b"Next")
            .and_then(Object::as_reference)
            .expect("next");
        let next = doc.get_dictionary(next).expect("next dict");
        assert!(next.get(b"Dest").is_err());
        assert!(next.get(b"Prev").is_ok());
    }
}
