# /// script
# requires-python = ">=3.12,<3.14"
# dependencies = [
#     "ctranslate2==4.8.4",
#     "huggingface_hub==2.4.0",
#     "sentencepiece==0.2.2",
#     "torch==2.15.0",
#     "transformers==5.22.0",
# ]
#
# [tool.uv]
# exclude-newer = "2026-10-30T00:00:00Z"
# ///
"""FuguMT を CTranslate2 形式へ変換し、lokutrans のローカルキャッシュへ置く。

`uv run scripts/convert-models.py [--output DIR]` で実行する。依存の版は上の
スクリプトメタデータ (PEP 723) で固定し、間接依存は `exclude-newer` の日付で固定する。
"""

from __future__ import annotations

import argparse
import os
import shutil
from pathlib import Path


MODELS = (
    ("staka/fugumt-en-ja", "en-ja"),
    ("staka/fugumt-ja-en", "ja-en"),
)


def models_root() -> Path:
    cwd = Path.cwd()
    if (cwd / "portable").is_file():
        return cwd / "data" / "models"

    local = os.environ.get("LOCALAPPDATA")
    if not local:
        raise SystemExit("LOCALAPPDATA が設定されていません。Windows で実行してください。")
    return Path(local) / "lokutrans" / "models"


def convert(src_repo: str, dest: Path) -> None:
    # 依存はスクリプトメタデータで入るため、実行ファイルの PATH 解決に頼らず API を直接呼ぶ
    from ctranslate2.converters import TransformersConverter

    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists():
        shutil.rmtree(dest)

    # lokutrans-manifest.toml は書かない。アプリは手元変換を固定版の自動更新対象外とみなす

    converter = TransformersConverter(
        src_repo,
        copy_files=["source.spm", "target.spm", "tokenizer_config.json"],
    )
    converter.convert(str(dest), quantization="int8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--output",
        type=Path,
        help="出力先 (既定: ポータブルなら ./data/models、通常は LOCALAPPDATA 配下の lokutrans/models)",
    )
    args = parser.parse_args()

    root = args.output or models_root()
    print(f"出力先: {root}")
    for repo, name in MODELS:
        dest = root / name
        print(f"変換中: {repo} -> {dest}")
        convert(repo, dest)
    print("完了")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
