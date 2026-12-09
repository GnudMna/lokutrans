//! 推論スレッド数の決定
//!
//! `CTranslate2` の既定 (最大 4) では多コア CPU を使い切れないため、性能コア (P コア) の物理コア数に合わせる
//! E コアや SMT の論理コアまで使うと、同期待ちが増えて既定より遅くなることがあるため数えない
//! ファイル翻訳では、コアが十分にあればモデルを複製して複数の作業単位を並列に動かす

#![expect(
    unsafe_code,
    reason = "P コア数の取得 (`GetLogicalProcessorInformationEx`)。docs/dev/quality.md の Lint 方針で許可"
)]

use std::num::NonZero;
use std::sync::OnceLock;

use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};

// ======================================================================
// 定数
// ======================================================================

/// `CTranslate2` が自動選択するスレッド数の上限
const DEFAULT_MAX_THREADS: usize = 4;
/// 設定されていれば `CTranslate2` がスレッド数として読む環境変数
const THREADS_ENV: &str = "OMP_NUM_THREADS";
/// ファイル翻訳でモデルを複製して並列にするのに要る最小のスレッド数
///
/// これ未満では複製しても 1 つあたりのスレッドが減る分を取り戻せない
const MIN_THREADS_FOR_REPLICAS: usize = 8;
/// ファイル翻訳で並列に動かすモデルの複製数
const FILE_REPLICAS: usize = 2;
/// レコード先頭の `Relationship` (i32) と `Size` (u32) のバイト数
const RECORD_HEADER_BYTES: usize = 8;
/// レコード内の `PROCESSOR_RELATIONSHIP::EfficiencyClass` の位置
const EFFICIENCY_CLASS_OFFSET: usize = 9;
/// `RelationProcessorCore` の値
const RELATION_PROCESSOR_CORE: i32 = 0;

// ======================================================================
// 型
// ======================================================================

/// 翻訳器の並列構成
///
/// 複製ごとに `threads_per_replica` のスレッドを持ち、複製の数だけ作業単位を同時に処理する
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Parallelism {
    /// モデルの複製数。2 以上ではモデルの分だけ常駐メモリが増える
    pub replicas: usize,
    /// 複製 1 つに割り当てるスレッド数。`0` は自動選択
    pub threads_per_replica: usize,
}

// ======================================================================
// パブリック関数
// ======================================================================

/// 対話用の並列構成を返す
///
/// 1 回の依頼は 1 つの作業単位に収まるため、複製せずスレッドを全部使う
///
/// # Returns
/// * `Parallelism` - 複製 1 つ、スレッドは P コアの物理コア数
pub(super) fn interactive_parallelism() -> Parallelism {
    Parallelism {
        replicas: 1,
        threads_per_replica: total_threads(),
    }
}

/// ファイル翻訳用の並列構成を返す
///
/// P コアの物理コアが十分にあるとき、モデルを複製してスレッドを等分する
/// 足りないとき、またはスレッド数を自動選択に任せているときは対話用と同じ
///
/// # Returns
/// * `Parallelism` - 複製数と複製ごとのスレッド数
pub(super) fn file_parallelism() -> Parallelism {
    split_for_replicas(total_threads())
}

// ======================================================================
// プライベート関数
// ======================================================================

/// 推論に使う総スレッド数を返す
///
/// コア構成の取得は最初の 1 回だけ行う
///
/// # Returns
/// * `usize` - P コアの物理コア数を基にしたスレッド数。`0` は自動選択
fn total_threads() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(inference_threads)
}

/// 総スレッド数から、複製してスレッドを等分した構成を決める
///
/// # Arguments
/// * `total` - 総スレッド数。`0` は自動選択
///
/// # Returns
/// * `Parallelism` - `MIN_THREADS_FOR_REPLICAS` 以上なら `FILE_REPLICAS` 個に等分、未満なら複製しない
const fn split_for_replicas(total: usize) -> Parallelism {
    if total < MIN_THREADS_FOR_REPLICAS {
        return Parallelism {
            replicas: 1,
            threads_per_replica: total,
        };
    }
    Parallelism {
        replicas: FILE_REPLICAS,
        threads_per_replica: total / FILE_REPLICAS,
    }
}

/// 翻訳器全体に割り当てる推論スレッド数を求める
///
/// P コアの物理コア数を使い、既定より少なくはしない
/// `OMP_NUM_THREADS` があるとき、またはコア構成を取れないときは `CTranslate2` の自動選択に任せる
///
/// # Returns
/// * `usize` - 総スレッド数。`0` は自動選択
fn inference_threads() -> usize {
    if std::env::var_os(THREADS_ENV).is_some() {
        return 0;
    }
    let Some(performance) = processor_core_records().and_then(|bytes| performance_cores(&bytes))
    else {
        log::warn!("CPU のコア構成を取得できず、推論スレッド数を自動選択に任せます");
        return 0;
    };
    let logical = std::thread::available_parallelism().map_or(1, NonZero::get);
    thread_count(performance, logical)
}

/// P コア数と論理コア数からスレッド数を決める
///
/// P コアが既定の上限より少ない CPU では既定 (`min(4, 論理コア数)`) を下回らない
///
/// # Arguments
/// * `performance` - P コアの物理コア数
/// * `logical` - 使える論理コア数
///
/// # Returns
/// * `usize` - スレッド数
fn thread_count(performance: usize, logical: usize) -> usize {
    performance.max(DEFAULT_MAX_THREADS.min(logical))
}

/// 物理コアごとのレコード列から、最も性能の高い効率クラスのコア数を数える
///
/// ハイブリッドでない CPU は全コアが同じクラスなので、物理コア数になる
///
/// # Arguments
/// * `bytes` - `GetLogicalProcessorInformationEx(RelationProcessorCore)` の結果
///
/// # Returns
/// * `Option<usize>` - P コアの物理コア数。レコードが壊れているか空なら `None`
fn performance_cores(bytes: &[u8]) -> Option<usize> {
    // (最上位の効率クラス, そのコア数)
    let mut top: Option<(u8, usize)> = None;
    let mut rest = bytes;
    while !rest.is_empty() {
        let header = rest.get(..RECORD_HEADER_BYTES)?;
        let relationship = i32::from_ne_bytes(header[..4].try_into().ok()?);
        let size = usize::try_from(u32::from_ne_bytes(header[4..].try_into().ok()?)).ok()?;
        if size <= EFFICIENCY_CLASS_OFFSET || size > rest.len() {
            return None;
        }
        if relationship == RELATION_PROCESSOR_CORE {
            let class = rest[EFFICIENCY_CLASS_OFFSET];
            top = match top {
                Some((current, count)) if class == current => Some((current, count + 1)),
                Some((current, count)) if class < current => Some((current, count)),
                _ => Some((class, 1)),
            };
        }
        rest = &rest[size..];
    }
    top.map(|(_, count)| count)
}

/// 物理コアごとのレコード列を OS から取得する
///
/// # Returns
/// * `Option<Vec<u8>>` - レコード列のバイト。取得に失敗したら `None`
fn processor_core_records() -> Option<Vec<u8>> {
    let mut length = 0_u32;
    // SAFETY: バッファを渡さず、必要なバイト数だけを `length` へ受け取る。失敗 (バッファ不足) は想定どおり
    let _ =
        unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &raw mut length) };
    let capacity = usize::try_from(length).ok()?;
    if capacity == 0 {
        return None;
    }
    // u64 で確保して構造体の 8 バイト境界に揃える
    let mut buffer = vec![0_u64; capacity.div_ceil(size_of::<u64>())];
    // SAFETY: `buffer` は `length` バイト以上あり 8 バイト境界に揃い、呼び出しのあいだ生きている
    unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            Some(
                buffer
                    .as_mut_ptr()
                    .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>(),
            ),
            &raw mut length,
        )
    }
    .ok()?;
    let mut bytes: Vec<u8> = buffer.iter().flat_map(|word| word.to_ne_bytes()).collect();
    bytes.truncate(usize::try_from(length).ok()?);
    Some(bytes)
}

// ======================================================================
// テスト
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// 指定した効率クラスの物理コアレコードを並べる (実際のレコードと同じ 48 バイト)
    fn records(classes: &[u8]) -> Vec<u8> {
        classes
            .iter()
            .flat_map(|&class| {
                let mut record = vec![0_u8; 48];
                record[..4].copy_from_slice(&RELATION_PROCESSOR_CORE.to_ne_bytes());
                record[4..8].copy_from_slice(&48_u32.to_ne_bytes());
                record[EFFICIENCY_CLASS_OFFSET] = class;
                record
            })
            .collect()
    }

    /// ハイブリッド CPU では最上位クラスのコアだけを数えること
    #[test]
    fn counts_only_top_efficiency_class() {
        // E コア 12 (クラス 0) のあとに P コア 8 (クラス 1)。並び順に依らない
        let mut classes = vec![0; 12];
        classes.extend([1; 8]);
        assert_eq!(performance_cores(&records(&classes)), Some(8));
    }

    /// ハイブリッドでない CPU では全物理コアを数えること
    #[test]
    fn counts_all_cores_without_hybrid() {
        assert_eq!(performance_cores(&records(&[0; 6])), Some(6));
    }

    /// 空または壊れたレコード列では数えないこと
    #[test]
    fn rejects_empty_or_broken_records() {
        assert_eq!(performance_cores(&[]), None);
        // ヘッダ途中で切れている
        assert_eq!(performance_cores(&records(&[0])[..4]), None);
        // `Size` がレコードの残りより大きい
        let mut oversized = records(&[0]);
        oversized[4..8].copy_from_slice(&96_u32.to_ne_bytes());
        assert_eq!(performance_cores(&oversized), None);
        // `Size` が 0 で先へ進めない
        let mut zero = records(&[0]);
        zero[4..8].copy_from_slice(&0_u32.to_ne_bytes());
        assert_eq!(performance_cores(&zero), None);
    }

    /// P コアが少ない CPU では既定のスレッド数を下回らないこと
    #[test]
    fn thread_count_keeps_default_floor() {
        // P コア 2 + E コア 8 の CPU は既定の 4
        assert_eq!(thread_count(2, 10), 4);
        // 論理コアが 4 未満なら論理コア数
        assert_eq!(thread_count(2, 2), 2);
        // P コアが多ければそのコア数
        assert_eq!(thread_count(8, 20), 8);
    }

    /// コアが十分なときだけ複製してスレッドを等分すること
    #[test]
    fn split_for_replicas_requires_enough_threads() {
        // 8 未満は複製せず、スレッドも減らさない
        assert_eq!(
            split_for_replicas(7),
            Parallelism {
                replicas: 1,
                threads_per_replica: 7
            }
        );
        // 8 以上は 2 つに等分する
        assert_eq!(
            split_for_replicas(8),
            Parallelism {
                replicas: 2,
                threads_per_replica: 4
            }
        );
        assert_eq!(
            split_for_replicas(12),
            Parallelism {
                replicas: 2,
                threads_per_replica: 6
            }
        );
    }

    /// 自動選択 (0) のときは複製しないこと
    #[test]
    fn split_for_replicas_keeps_auto_threads_single() {
        assert_eq!(
            split_for_replicas(0),
            Parallelism {
                replicas: 1,
                threads_per_replica: 0
            }
        );
    }

    /// 実機でコア構成を取得でき、1 以上の P コアを数えること
    #[test]
    fn reads_processor_cores_on_this_machine() {
        let bytes = processor_core_records().expect("コア構成の取得");
        let performance = performance_cores(&bytes).expect("レコードの解析");
        let logical = std::thread::available_parallelism().map_or(1, NonZero::get);
        // 物理コア数は論理コア数を超えない
        assert!((1..=logical).contains(&performance));
    }
}
