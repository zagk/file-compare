"""파일 비교 분석기 아이콘 생성 스크립트.

 Pillow가 설치되어 있어야 합니다:
     pip install pillow
 실행:
     python tools/make_icon.py
 결과:
     assets/icon.png
     assets/icon.ico
"""

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
ASSETS.mkdir(parents=True, exist_ok=True)

SCALE = 4
SIZE = 256 * SCALE


def main() -> None:
    image = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)

    # 둥근 사각형 배경 그라데이션
    bg = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    bg_draw = ImageDraw.Draw(bg)
    top = (30, 39, 61)
    bottom = (8, 11, 18)
    for y in range(SIZE):
        t = y / (SIZE - 1)
        color = tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3))
        bg_draw.line([(0, y), (SIZE, y)], fill=(*color, 255))

    radius = 56 * SCALE
    mask = Image.new("L", (SIZE, SIZE), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [8 * SCALE, 8 * SCALE, SIZE - 8 * SCALE, SIZE - 8 * SCALE],
        radius=radius,
        fill=255,
    )
    image.paste(bg, (0, 0), mask)
    draw.rounded_rectangle(
        [8 * SCALE, 8 * SCALE, SIZE - 8 * SCALE, SIZE - 8 * SCALE],
        radius=radius,
        outline=(84, 104, 148, 255),
        width=2 * SCALE,
    )

    def rrect(box, radius, fill, outline=None, width=0):
        draw.rounded_rectangle(
            [value * SCALE for value in box],
            radius=radius * SCALE,
            fill=fill,
            outline=outline,
            width=width * SCALE,
        )

    # 페이지 그림자
    rrect((48, 78, 126, 216), 12, (0, 0, 0, 90))
    rrect((136, 94, 216, 220), 12, (0, 0, 0, 90))

    # 좌/우 문서
    rrect((40, 60, 118, 200), 12, (246, 249, 253, 255), (188, 201, 220, 255), 2)
    rrect((128, 76, 210, 206), 12, (232, 239, 250, 255), (188, 201, 220, 255), 2)

    # 문서 상단 제목 바
    rrect((50, 70, 92, 77), 3, (91, 114, 157, 255))
    rrect((138, 86, 180, 93), 3, (91, 114, 157, 255))

    # 왼쪽 문서 본문
    for y, width in [
        (88, 56),
        (101, 44),
        (114, 56),
        (127, 38),
        (140, 52),
        (153, 46),
        (166, 56),
        (179, 42),
    ]:
        rrect((50, y, 50 + width, y + 5), 2, (166, 180, 201, 255))

    # 오른쪽 문서 본문
    for y, width in [
        (104, 58),
        (117, 46),
        (130, 58),
        (143, 40),
        (156, 54),
        (169, 48),
        (182, 58),
    ]:
        rrect((138, y, 138 + width, y + 5), 2, (166, 180, 201, 255))

    # 형광 하이라이트 (변경 = 노랑, 추가 = 초록)
    rrect((36, 109, 122, 126), 4, (232, 255, 63, 255))
    rrect((44, 114, 98, 121), 2, (34, 39, 26, 255))

    rrect((124, 138, 214, 155), 4, (139, 255, 122, 255))
    rrect((132, 143, 190, 150), 2, (34, 39, 26, 255))

    icon = image.resize((256, 256), Image.LANCZOS)
    icon.save(ASSETS / "icon.png")
    icon.save(
        ASSETS / "icon.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )


if __name__ == "__main__":
    main()
