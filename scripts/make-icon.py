# /// script
# requires-python = ">=3.12,<3.14"
# dependencies = ["pillow==13.0.0"]
# ///
"""Lokutrans のアプリアイコンと MSI 用ビットマップを書き出す

`uv run scripts/make-icon.py` で実行する。依存の版は上のスクリプトメタデータ (PEP 723) で固定する。
"""

from __future__ import annotations

from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

# ======================================================================
# 定数
# ======================================================================

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"

# theme.rs の配色に合わせる
BG = (16, 20, 24, 255)
ACCENT = (42, 154, 170, 255)
GLYPH = (255, 255, 255, 255)
# WiX の本文は黒文字なので、重ねる側は明るい地にする
PAPER = (241, 247, 248, 255)

ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)
MASTER = 1024
SUPERSAMPLE = 8

# タイルは全面塗り。角丸と字面は辺長に対する比率で決める
TILE_RADIUS_RATIO = 0.22
GLYPH_RATIO = 0.78
# 「文」は下側に重心があるので、視覚中心へ少し上げる
GLYPH_OFFSET_RATIO = -0.01

# トレイで潰れないことを確認済みの字形順。先頭から使える物を選ぶ
GLYPH_FONTS = (
    r"C:\Windows\Fonts\BIZ-UDGothicB.ttc",
    r"C:\Windows\Fonts\YuGothB.ttc",
    r"C:\Windows\Fonts\meiryob.ttc",
    r"C:\Windows\Fonts\msgothic.ttc",
)
UI_FONTS = (
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\YuGothR.ttc",
    r"C:\Windows\Fonts\meiryo.ttc",
)

# WiX v3 WixUI の指定サイズ (px)
WIX_BANNER_SIZE = (493, 58)
WIX_DIALOG_SIZE = (493, 312)
# WelcomeDlg の本文は X=135 DU ≈ 180px から始まる
WIX_DIALOG_SIDEBAR = 164


# ======================================================================
# フォント
# ======================================================================


def _load_font(paths: tuple[str, ...], size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    """候補パスを順に試し、最初に開けたフォントを返す"""
    for path in paths:
        try:
            return ImageFont.truetype(path, size)
        except OSError:
            continue
    return ImageFont.load_default()


def _glyph_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    return _load_font(GLYPH_FONTS, size)


def _ui_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    return _load_font(UI_FONTS, size)


# ======================================================================
# 描画
# ======================================================================


def _draw_centered(
    draw: ImageDraw.ImageDraw,
    text: str,
    center: tuple[float, float],
    font: ImageFont.FreeTypeFont | ImageFont.ImageFont,
    fill: tuple[int, int, int, int],
) -> None:
    """フォントのメトリクスではなく実インクの外接矩形を center へ合わせる"""
    left, top, right, bottom = draw.textbbox((0, 0), text, font=font)
    x = center[0] - (right - left) / 2 - left
    y = center[1] - (bottom - top) / 2 - top
    draw.text((x, y), text, font=font, fill=fill)


def render(size: int) -> Image.Image:
    """指定サイズのアイコンを描く

    トレイの 16px でも読めるよう、要素はティールのタイルと白の「文」だけに絞る。
    余白と枠は持たせず、字画を最大限に太く見せる。

    # Arguments
    * `size` - 出力する一辺の px

    # Returns
    * `Image.Image` - RGBA 画像
    """
    canvas = size * SUPERSAMPLE
    image = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle(
        [0, 0, canvas - 1, canvas - 1],
        radius=canvas * TILE_RADIUS_RATIO,
        fill=ACCENT,
    )
    _draw_centered(
        draw,
        "文",
        (canvas / 2, canvas / 2 + canvas * GLYPH_OFFSET_RATIO),
        _glyph_font(int(canvas * GLYPH_RATIO)),
        GLYPH,
    )
    return image.resize((size, size), Image.Resampling.LANCZOS)


# ======================================================================
# WiX 用ビットマップ
# ======================================================================


def render_wix_banner() -> Image.Image:
    """各ダイアログ上部のバナー (493 x 58) を描く

    # Returns
    * `Image.Image` - 実寸へ縮小した RGBA 画像
    """
    scale = 4
    width, height = WIX_BANNER_SIZE[0] * scale, WIX_BANNER_SIZE[1] * scale
    image = Image.new("RGBA", (width, height), PAPER)
    draw = ImageDraw.Draw(image)

    # 上端のブランドライン
    draw.rectangle([0, 0, width - 1, 3 * scale - 1], fill=ACCENT)

    icon = render(40 * scale)
    pad = 10 * scale
    image.alpha_composite(icon, (width - pad - icon.width, (height - icon.height) // 2))
    return image.resize(WIX_BANNER_SIZE, Image.Resampling.LANCZOS)


def render_wix_dialog() -> Image.Image:
    """Welcome / Exit の背景 (493 x 312) を描く

    # Returns
    * `Image.Image` - 実寸へ縮小した RGBA 画像
    """
    scale = 4
    width, height = WIX_DIALOG_SIZE[0] * scale, WIX_DIALOG_SIZE[1] * scale
    sidebar = WIX_DIALOG_SIDEBAR * scale
    accent_w = 4 * scale

    image = Image.new("RGBA", (width, height), PAPER)
    draw = ImageDraw.Draw(image)
    draw.rectangle([0, 0, sidebar - 1, height - 1], fill=BG)
    draw.rectangle([sidebar, 0, sidebar + accent_w - 1, height - 1], fill=ACCENT)

    mark_size = 96 * scale
    center = (sidebar // 2, int(height * 0.42))

    # タイルの背後にティールの薄明かりを敷き、暗い地から浮かせる
    glow = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    radius = 82 * scale
    ImageDraw.Draw(glow).ellipse(
        [center[0] - radius, center[1] - radius, center[0] + radius, center[1] + radius],
        fill=(42, 154, 170, 80),
    )
    image = Image.alpha_composite(image, glow.filter(ImageFilter.GaussianBlur(radius=18 * scale)))

    mark = render(mark_size)
    image.alpha_composite(mark, (center[0] - mark.width // 2, center[1] - mark.height // 2))

    draw = ImageDraw.Draw(image)
    font = _ui_font(15 * scale)
    label = "Lokutrans"
    left, _, right, _ = draw.textbbox((0, 0), label, font=font)
    draw.text(
        ((sidebar - (right - left)) // 2, center[1] + mark_size // 2 + 12 * scale),
        label,
        font=font,
        fill=(236, 250, 252, 255),
    )
    return image.resize(WIX_DIALOG_SIZE, Image.Resampling.LANCZOS)


# ======================================================================
# 書き出し
# ======================================================================


def dump_rgba(image: Image.Image, path: Path) -> None:
    """icon.rs が include_bytes! で読む生 RGBA を書く"""
    path.write_bytes(image.tobytes("raw", "RGBA"))


def write_bmp(image: Image.Image, path: Path) -> None:
    """WiX v3 が読める 24-bit BMP を書く"""
    image.convert("RGB").save(path, format="BMP")


def main() -> None:
    ASSETS.mkdir(exist_ok=True)
    render(MASTER).save(ASSETS / "icon.png", "PNG", optimize=True)

    frames = [render(side) for side in ICO_SIZES]
    frames[-1].save(
        ASSETS / "icon.ico",
        format="ICO",
        sizes=[(side, side) for side in ICO_SIZES],
        append_images=frames[:-1],
    )

    dump_rgba(render(32), ASSETS / "icon-32.rgba")
    dump_rgba(render(256), ASSETS / "icon-256.rgba")

    banner_path = ASSETS / "wix-banner.bmp"
    dialog_path = ASSETS / "wix-dialog.bmp"
    write_bmp(render_wix_banner(), banner_path)
    write_bmp(render_wix_dialog(), dialog_path)

    for path in (
        ASSETS / "icon.png",
        ASSETS / "icon.ico",
        ASSETS / "icon-32.rgba",
        ASSETS / "icon-256.rgba",
        banner_path,
        dialog_path,
    ):
        print(f"wrote {path} ({path.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
