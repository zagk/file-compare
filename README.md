# 파일 비교 분석기 (file-compare) v0.1.0

두 파일을 좌우 창에 끌어다 놓으면 **해시값과 내용을 한눈에 비교**해 주는 Windows 데스크톱 앱입니다.
Rust + [egui/eframe](https://github.com/emilk/egui) 으로 만들었습니다.

![미리보기](docs/preview.png)

## 주요 기능

- **드래그 앤 드롭**: 왼쪽 창에 파일 A, 오른쪽 창에 파일 B를 끌어다 놓으면 즉시 비교합니다.
  - 파일 두 개를 한 번에 끌어다 놓으면 자동으로 좌/우에 배치됩니다.
  - `📂` 버튼으로 파일 선택 대화상자를 열 수 있습니다.
- **해시 비교**: CRC32, MD5, SHA-1, SHA-256, SHA-512를 한 번의 파일 읽기로 계산합니다.
  - 알고리즘별 일치(`=`) / 불일치(`≠`) 표시
  - 해시값 클릭 → 클립보드 복사, 마우스 오버 → 전체 값 확인
  - "두 파일 내용 동일 / 내용 다름" 판정 (크기 + SHA-256 기준)
  - 큰 파일도 UI가 멈추지 않도록 별도 스레드에서 계산
- **텍스트 비교**: 라인 단위 side-by-side diff
  - 변경 = 형광 노랑, 추가 = 형광 초록, 삭제 = 형광 핑크
  - 원본 라인 번호 표시, 차이 라인에 마우스를 올리면 전체 내용 표시
  - `차이만 보기` 토글
  - CRLF/LF, 파일 끝 개행 차이 경고
- **바이너리 비교**: 16바이트 단위 hex diff
  - 다른 바이트를 형광색으로 표시
  - 첫 번째 차이 오프셋, 미리보기 구간 차이 바이트 수 표시
  - 512 KiB까지 미리보기 비교, 전체 동일 여부는 해시로 판정
- **다크/라이트 테마**, `모두 지우기`
- 실행 시 파일 경로를 인자로 넘길 수 있습니다.

## 폰트

한글 폰트는 아래 우선순위로 적용됩니다.

1. **나눔고딕코딩** — 앱에 내장 (`assets/fonts/NanumGothicCoding-Regular.ttf`)
2. **나눔고딕** — 앱에 내장 (`assets/fonts/NanumGothic-Regular.ttf`)
3. **맑은 고딕** — Windows 시스템 폰트 (`C:\Windows\Fonts\malgun.ttf`)

나눔 폰트는 [네이버 한글한글 아름답게](https://hangeul.naver.com/fonts/search?f=nanum)에서 배포하는
오픈소스 폰트이며, SIL Open Font License 1.1로 배포됩니다.
라이선스 전문은 `assets/fonts/OFL-NanumGothic.txt`, `assets/fonts/OFL-NanumGothicCoding.txt`에 포함되어 있습니다.

## 실행

```powershell
# 개발 실행
cargo run

# 파일 두 개를 바로 열기
cargo run -- "C:\path\left.txt" "C:\path\right.txt"

# 릴리스 빌드
cargo build --release
.\target\release\file-compare.exe
```

빌드된 실행 파일은 `target\release\file-compare.exe` 입니다.
Windows 창 제목과 앱 상단에 버전(`v0.1.0`)이 표시됩니다.

## 사용법

1. 왼쪽 카드에 비교할 원본 파일을 드래그합니다.
2. 오른쪽 카드에 비교할 대상 파일을 드래그합니다.
3. 상단 카드에서 해시 일치 여부와 전체 판정을 확인합니다.
4. 아래 영역에서 `텍스트 비교` / `바이트 비교` 탭을 선택해 차이를 확인합니다.
5. 형광색으로 칠해진 부분이 서로 다른 내용입니다.

## 제한 사항

- 텍스트 diff는 UTF-8 텍스트, 8 MiB 이하, 최대 60,000행까지 표시합니다.
  (초과 시 바이트 비교로 자동 전환되거나 일부만 표시됩니다.)
- hex 미리보기는 각 파일의 앞 512 KiB까지만 표시합니다.
- 해시는 파일 전체를 읽어 계산하므로 아주 큰 파일은 시간이 걸릴 수 있습니다.
- 나눔 폰트가 내장되어 있어 별도 폰트 설치 없이 동작합니다.
  내장 폰트에 없는 일부 기호/이모지는 egui 기본 폰트로 대체됩니다.

## 기술 스택

| 구분 | 사용 |
| --- | --- |
| GUI | `eframe` / `egui` 0.29 |
| 해시 | `crc32fast`, `md-5`, `sha1`, `sha2` |
| Diff | `similar` |
| 파일 대화상자 | `rfd` |
| 시간 표시 | `chrono` |
| 한글 폰트 | 나눔고딕코딩 · 나눔고딕 (내장, OFL) |

## 프로젝트 구조

```
src/
  main.rs      앱 진입점, 창 설정 및 버전 표시
  app.rs       UI, 드래그 앤 드롭, 상태 관리, diff 렌더링
  hashing.rs   CRC32/MD5/SHA 계열 해시 계산 (백그라운드 스레드)
  diff.rs      텍스트 라인 diff / 바이트 diff 모델 (단위 테스트 포함)
assets/fonts/  내장 나눔 폰트 및 OFL 라이선스
docs/          README 미리보기 이미지
```

## 테스트

```powershell
cargo test
```

해시 알려진 값, 텍스트 diff(변경/추가/삭제, CRLF 무시), 바이트 diff를 검증합니다.
