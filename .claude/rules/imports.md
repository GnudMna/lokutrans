---
paths:
  - "**/*.rs"
---

# use 文規約

`use` 文は次の順序で並べ、**隣接するグループの間に空行を1行入れる。** 存在しないグループは省略する。

1. `std::` — 標準ライブラリ
2. 外部クレート — バイナリ側 (`main.rs`・`desktop/`・`webui/`) と本体の `tests/` から参照するライブラリ `lokutrans::` もここに含め、他の外部クレートと空行で分けない
3. クレート内部 — `self::` → `super::` → `crate::` → 同じモジュールで `mod` 宣言した子モジュール (`use view::...` など) の順

グループ内では空行を入れない。並びは rustfmt に従う。グループ 1・2 はパス全体のアルファベット順、グループ 3 は上記の接頭辞順で、同じ接頭辞の中はアルファベット順になる (rustfmt が空行のない範囲を自動で整列するため、これと違う順にすると `cargo fmt --check` が失敗する)。`use` ブロックの直後にも空行を1行入れてから次のコード (セクション区切り・定義など) を書く。

`lib.rs` と `main.rs` では `mod` 宣言を `use` より前に置く。`main.rs` はバイナリ側のモジュール (`desktop` / `webui`) を宣言し、起動処理 (単一インスタンス・ログ・UI の起動) だけを持つ。UI の実装は `webui/`、画面に依存しない処理は `desktop/` に置く。

```rust
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::detect::TranslationDirection;
use crate::error::Error;
use crate::paths;

// ======================================================================
// 定数
// ======================================================================
```

```rust
use std::time::{Duration, Instant};

use lokutrans::{ClipboardError, Error};
use tao::event_loop::EventLoopProxy;

use super::Controller;
use crate::desktop::clipboard;
use crate::desktop::status::StatusTone;
```

## 書かないこと

- グループをまたいだ空行の欠如、またはグループ内の不要な空行
- `lokutrans::` を他の外部クレートと空行で分けた独立グループ
- `super` / `crate` を外部クレートより前に置く並び
- グループ内のアルファベット順でない並び
